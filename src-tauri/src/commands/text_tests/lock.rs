//! Cross-process curator mutation contention, exercised through a child process.

use super::*;
use crate::library::sweep::lock_dir;
use std::io::Read;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

const DIR_VAR: &str = "SCRIPTORIUM_TEXT_LOCK_TEST_DIR";
const READY_VAR: &str = "SCRIPTORIUM_TEXT_LOCK_TEST_READY";

/// The ignored helper the parent spawns. It holds the job lock and waits for stdin to close.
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

struct Helper(Child);

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_helper(book: &TextBook) -> (Helper, ChildStdin) {
    let ready = book.ocr_dir().join("lock-ready");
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
    let helper = Helper(child);
    let start = Instant::now();
    while !ready.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the helper did not become ready"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    (helper, stdin)
}

#[test]
fn a_second_process_makes_text_mutations_busy() {
    let book = TextBook::new("second-process-busy", 2);
    let jobs = test_jobs();
    let (mut helper, stdin) = start_helper(&book);
    let err = save_text_core(
        &jobs,
        &book.0,
        0,
        &save_req(
            CuratorSourceBase::None,
            "",
            "c1",
            vec![vec![("hello", None)]],
        ),
    )
    .unwrap_err();
    assert_eq!(err.kind, "Busy");
    assert_eq!(
        err.status.as_ref().map(|status| status.state),
        Some(JobState::Busy)
    );
    assert!(!book.page(0).exists());
    let repair = repair_text_core(&jobs, &book.0, 0, "invalid:abc", "r1").unwrap_err();
    assert_eq!(repair.kind, "Busy");
    drop(stdin);
    let start = Instant::now();
    loop {
        if let Ok(Some(_)) = helper.0.try_wait() {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the helper did not exit"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let saved = save_text_core(
        &jobs,
        &book.0,
        0,
        &save_req(
            CuratorSourceBase::None,
            "",
            "c2",
            vec![vec![("hello", None)]],
        ),
    )
    .expect("save after the second process releases the lock");
    assert_eq!(saved.view.published_text.as_deref(), Some("hello"));
}
