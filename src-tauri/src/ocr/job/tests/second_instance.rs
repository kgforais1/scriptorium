//! The cross-instance job lock, exercised through a real child process.

use super::*;
use std::io::Read;
use std::process::{Child, ChildStdin, Command, Stdio};

const DIR_VAR: &str = "SCRIPTORIUM_OCR_LOCK_TEST_DIR";
const READY_VAR: &str = "SCRIPTORIUM_OCR_LOCK_TEST_READY";

/// The ignored helper the parent spawns. It takes the job lock, signals readiness, and waits
/// for stdin to close. Run directly without the variables, it returns at once.
#[test]
#[ignore]
fn lock_helper() {
    let Some(dir) = std::env::var_os(DIR_VAR) else {
        return;
    };
    let Some(ready) = std::env::var_os(READY_VAR) else {
        return;
    };
    let book = PathBuf::from(dir);
    let _lock = lock_dir(&book.join("ocr"), JOB_LOCK).unwrap();
    std::fs::write(PathBuf::from(ready), b"ready").unwrap();
    let mut sink = String::new();
    let _ = std::io::stdin().read_to_string(&mut sink);
}

/// Kills and reaps the child on every exit path.
struct Helper(Child);

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Spawn the helper with child-only environment, and wait for its ready file.
fn start_helper(book: &TestBook) -> (Helper, ChildStdin) {
    let ready = book.0.join("lock-ready");
    let module = module_path!()
        .strip_prefix("scriptorium_lib::")
        .unwrap_or(module_path!());
    let name = format!("{module}::lock_helper");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg(name)
        .arg("--ignored")
        .env(DIR_VAR, &book.0)
        .env(READY_VAR, &ready)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the lock helper");
    let stdin = child.stdin.take().expect("helper stdin");
    let mut helper = Helper(child);
    wait_until("the helper ready file", || {
        if ready.exists() {
            return Some(());
        }
        if let Ok(Some(status)) = helper.0.try_wait() {
            panic!("the lock helper exited early: {status}");
        }
        None
    });
    (helper, stdin)
}

/// A book with an `ocr/` folder and an invalid marker the helper must not touch.
fn busy_book(name: &str) -> (TestBook, Vec<u8>) {
    let book = TestBook::new(name, 1);
    std::fs::create_dir_all(book.ocr_dir()).unwrap();
    let marker = b"{".to_vec();
    std::fs::write(book.ocr_dir().join("forced.json"), &marker).unwrap();
    (book, marker)
}

#[test]
fn a_second_instance_makes_start_and_status_busy() {
    let (book, marker) = busy_book("second-instance-busy");
    let (mut helper, stdin) = start_helper(&book);
    let (fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 1);
    let started = jobs.start(&book.0, true).unwrap();
    assert_eq!(started.state, JobState::Busy);
    assert_eq!(started.seq, 0);
    assert!(started.pages.is_empty());
    assert!(started.reason.is_none());
    let status = book_status(&book.0, &jobs).unwrap();
    assert_eq!(status.state, JobState::Busy);
    assert!(fake.calls().is_empty());
    assert!(!book.page(0).exists());
    assert!(!book.ocr_dir().join("index.json").exists());
    assert_eq!(
        std::fs::read(book.ocr_dir().join("forced.json")).unwrap(),
        marker
    );
    drop(stdin);
    wait_until("the helper exit", || {
        matches!(helper.0.try_wait(), Ok(Some(_))).then_some(())
    });
    let status = book_status(&book.0, &jobs).unwrap();
    assert_ne!(status.state, JobState::Busy);
    assert!(book.ocr_dir().join("forced.json").exists());
}

#[test]
fn killing_the_second_instance_clears_busy() {
    let (book, _marker) = busy_book("second-instance-kill");
    let (mut helper, _stdin) = start_helper(&book);
    let (_fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 1);
    assert_eq!(jobs.start(&book.0, true).unwrap().state, JobState::Busy);
    helper.0.kill().unwrap();
    helper.0.wait().unwrap();
    let status = book_status(&book.0, &jobs).unwrap();
    assert_ne!(status.state, JobState::Busy);
}
