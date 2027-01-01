using System;
using System.Globalization;
using System.IO;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Windows.Forms;
using Microsoft.Web.WebView2.Core;

namespace WebView2Harness;

internal static class Program
{
    private sealed class Args
    {
        public string Url = "";
        public string StubPath = "";
        public string ResultPath = "";
        public double Timeout;
        public int Width;
        public int Height;
        public string ExpectedIndicator = "";
        public int ExpectedLoaded;
        public bool RequireWorker;
        public int QuietMs;
        public int ExpectedWorkerPages;
        public string UserDataDir = "";
    }

    private sealed class Harness : Form
    {
        private readonly Args _args;
        private readonly Uri _origin;
        private readonly bool _requireWorker;
        private readonly int _expectedLoaded;
        private readonly int _expectedWorkerPages;
        private readonly int _quietMs;
        // Held for the life of the form: the webview closes if its controller is collected.
        private CoreWebView2Controller _controller;
        private CoreWebView2 _view;
        private string _runtimeVersion;
        private bool _wrote;
        private string _timeoutPayload;
        private bool _polling;
        private bool _finishing;
        private int? _lastActivity;
        private DateTime? _stableSince;
        private string _lastStatus = "";
        // WinForms timers tick on the UI thread, the only thread allowed to call WebView2.
        private readonly System.Windows.Forms.Timer _statusTimer = new() { Interval = 100 };
        private readonly System.Windows.Forms.Timer _timeoutTimer = new();

        public Harness(Args args) : base()
        {
            _args = args;
            _origin = new Uri(args.Url);
            _requireWorker = args.RequireWorker;
            _expectedLoaded = args.ExpectedLoaded;
            _expectedWorkerPages = args.ExpectedWorkerPages;
            _quietMs = args.QuietMs;
            ClientSize = new System.Drawing.Size(args.Width, args.Height);
            _statusTimer.Tick += (_, _) => PollStatus();
            _timeoutTimer.Interval = Math.Max(1, (int)Math.Ceiling(args.Timeout * 1000));
            _timeoutTimer.Tick += (_, _) => OnTimeout();
        }

        protected override void OnLoad(EventArgs e)
        {
            base.OnLoad(e);
            _timeoutTimer.Start();
            CreateWebView();
        }

        private async void CreateWebView()
        {
            try
            {
                var env = await CoreWebView2Environment.CreateAsync(null, _args.UserDataDir, null);
                _runtimeVersion = env.BrowserVersionString;
                var options = env.CreateCoreWebView2ControllerOptions();
                _controller = await env.CreateCoreWebView2ControllerAsync(Handle, options);
                _controller.Bounds = ClientRectangle;
                _controller.IsVisible = true;
                _view = _controller.CoreWebView2;
                _view.NavigationStarting += OnNavigationStarting;
                _view.NavigationCompleted += (_, e) =>
                {
                    if (!e.IsSuccess) { Fail("navigation_error", e.WebErrorStatus.ToString()); }
                };
                _view.ProcessFailed += (_, e) =>
                    Fail("webprocess_exited", $"{e.ProcessFailedKind}: {e.Reason} ({e.ExitCode})");
                await _view.AddScriptToExecuteOnDocumentCreatedAsync(File.ReadAllText(_args.StubPath));
                _view.Navigate(_args.Url);
                _statusTimer.Start();
            }
            catch (Exception ex)
            {
                Fail("navigation_error", ex.ToString());
            }
        }

        private void OnNavigationStarting(object sender, CoreWebView2NavigationStartingEventArgs e)
        {
            bool allowed = false;
            if (Uri.TryCreate(e.Uri, UriKind.Absolute, out Uri uri))
            {
                allowed = (uri.Scheme == _origin.Scheme && uri.Host == _origin.Host
                    && uri.Port == _origin.Port)
                    || uri.OriginalString.Equals("about:blank", StringComparison.OrdinalIgnoreCase);
            }
            if (!allowed) { e.Cancel = true; }
        }

        private async void PollStatus()
        {
            if (_wrote || _timeoutPayload != null || _polling || _finishing || _view == null) { return; }
            _polling = true;
            try
            {
                string result = await _view.ExecuteScriptAsync(
                    "window.__phase3Status ? window.__phase3Status() : ''");
                if (_wrote || _timeoutPayload != null) { return; }
                string inner = JsonSerializer.Deserialize<string>(result);
                if (string.IsNullOrEmpty(inner)) { return; }
                _lastStatus = inner;
                using JsonDocument doc = JsonDocument.Parse(inner);
                HandleStatus(doc.RootElement);
            }
            catch (Exception ex)
            {
                Console.WriteLine("PHASE3_POLL_ERROR:" + ex.Message);
            }
            finally
            {
                _polling = false;
            }
        }

        private void HandleStatus(JsonElement obj)
        {
            bool ok = obj.TryGetProperty("ready", out var ready) && ready.GetString() == "true"
                && obj.TryGetProperty("turning", out var turning) && turning.GetString() == "false"
                && obj.TryGetProperty("indicator", out var indicator) && indicator.GetString() == _args.ExpectedIndicator
                && obj.TryGetProperty("loaded", out var loaded) && loaded.GetInt32() >= _expectedLoaded
                && (!obj.TryGetProperty("inflight", out var inflight) || inflight.GetInt32() == 0)
                && (!obj.TryGetProperty("workerPages", out var workerPages) || workerPages.GetInt32() >= _expectedWorkerPages)
                && (!_requireWorker || (obj.TryGetProperty("workerReady", out var workerReady) && workerReady.GetBoolean()));
            int? activity = obj.TryGetProperty("activity", out var act) ? act.GetInt32() : null;
            if (ok)
            {
                if (_lastActivity != activity || _stableSince == null)
                {
                    _lastActivity = activity;
                    _stableSince = DateTime.UtcNow;
                }
                else if ((DateTime.UtcNow - _stableSince.Value).TotalMilliseconds >= _quietMs)
                {
                    Finish();
                }
            }
            else
            {
                _lastActivity = activity;
                _stableSince = null;
            }
        }

        private async void Finish()
        {
            if (_finishing || _wrote || _timeoutPayload != null || _view == null) { return; }
            _finishing = true;
            _statusTimer.Stop();
            string inner;
            try
            {
                string result = await _view.ExecuteScriptAsync(
                    "window.__phase3Snapshot ? window.__phase3Snapshot() : ''");
                inner = JsonSerializer.Deserialize<string>(result);
            }
            catch (Exception ex)
            {
                Fail("snapshot_error", ex.Message);
                return;
            }
            if (_wrote || _timeoutPayload != null) { return; }
            if (string.IsNullOrEmpty(inner))
            {
                Fail("snapshot_error", "empty snapshot");
                return;
            }
            WriteResult(inner);
            Console.WriteLine("PHASE3_DONE");
        }

        private void Fail(string key, string message)
        {
            Console.WriteLine($"PHASE3_FAIL:{key}:{message}");
            if (_wrote || _timeoutPayload != null) { return; }
            WriteResult(JsonSerializer.Serialize(
                new System.Collections.Generic.Dictionary<string, string> { [key] = message }));
        }

        private void WriteResult(string json)
        {
            if (_wrote) { return; }
            string target = _args.ResultPath;
            string temp = Path.Combine(Path.GetDirectoryName(target) ?? ".",
                "." + Path.GetFileName(target) + "." + Guid.NewGuid() + ".tmp");
            try
            {
                JsonNode payload = JsonNode.Parse(json);
                payload["runtimeVersion"] = _runtimeVersion;
                File.WriteAllText(temp, payload.ToJsonString());
                File.Move(temp, target, true);
                _wrote = true;
            }
            catch (Exception ex)
            {
                Console.WriteLine("PHASE3_WRITE_ERROR:" + ex.Message);
                try { File.Delete(temp); } catch (Exception) { }
            }
        }

        private void OnTimeout()
        {
            if (_wrote) { return; }
            if (_timeoutPayload == null)
            {
                _timeoutPayload = JsonSerializer.Serialize(new { timeout = true, status = _lastStatus });
            }
            WriteResult(_timeoutPayload);
            Console.WriteLine("PHASE3_TIMEOUT");
        }
    }

    [STAThread]
    private static int Main(string[] args)
    {
        if (args.Length != 12)
        {
            Console.WriteLine(
                "usage: webview2-harness <url> <stub-js> <result-json> <timeout> <width> <height> "
                + "<expected-indicator> <expected-loaded> <require-worker:1|0> <quiet-ms> "
                + "<expected-worker-pages> <user-data-dir>");
            return 2;
        }
        var a = new Args();
        a.Url = args[0];
        a.StubPath = args[1];
        a.ResultPath = args[2];
        a.Timeout = double.Parse(args[3], CultureInfo.InvariantCulture);
        a.Width = int.Parse(args[4]);
        a.Height = int.Parse(args[5]);
        a.ExpectedIndicator = args[6];
        a.ExpectedLoaded = int.Parse(args[7]);
        a.RequireWorker = args[8] == "1";
        a.QuietMs = int.Parse(args[9]);
        a.ExpectedWorkerPages = int.Parse(args[10]);
        a.UserDataDir = args[11];
        var harness = new Harness(a);
        Application.Run(harness);
        return 0;
    }
}
