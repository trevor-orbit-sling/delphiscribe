using System.Buffers.Binary;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text.Json;

namespace DelphiScribe;

internal sealed class DictationApp : ApplicationContext
{
    private readonly LiveModel _model = LiveModel.Bundled();
    private SettingsWindow _settings = null!;
    private CancellationTokenSource? _modelJob;
    private string? _activeModel;
    private bool _canCancelDownload;
    private string ManagedModel => Path.Combine(_data, "models", "verified", _model.Filename);
    private readonly string _data = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "DelphiScribe");
    private readonly Control _dispatcher = new();
    private readonly WaveCapture _microphone = new();
    private readonly WindowOverlay _overlay = new();
    private readonly NotifyIcon _tray;
    private readonly ToolStripMenuItem _status = new("Starting") { Enabled = false };
    private readonly ToolStripMenuItem _copy = new("Copy last transcript") { Enabled = false };
    private readonly System.Windows.Forms.Timer _timeout = new();
    private ShortcutListener? _shortcut;
    private EngineClient? _engine;
    private Preferences _preferences;
    private Dictation? _session;
    private uint _nextId;
    private bool _ready, _quitting;
    private string _last = "";

    internal DictationApp()
    {
        _ = _dispatcher.Handle;
        _preferences = LoadPreferences();
        _microphone.Audio += RecordAudio;
        _microphone.Finished += FinishAudio;
        _microphone.Faulted += CaptureFailed;
        _timeout.Tick += (_, _) => TimedOut();

        _tray = new NotifyIcon
        {
            Icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath) ?? SystemIcons.Application,
            Text = "DelphiScribe",
            ContextMenuStrip = BuildMenu(),
            Visible = true
        };
        try
        {
            _shortcut = new ShortcutListener
            {
                Enabled = () => _ready && _session is null,
                IsRecording = () => _session is not null,
                Start = StartDictation,
                Finish = ReleaseShortcut,
                Cancel = CancelDictation,
                FocusChanged = SuppressAfterFocusChange
            };
        }
        catch (Exception error) when (error is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            Status(error.Message, notify: true);
        }

        _dispatcher.BeginInvoke(() => InitializeModel());
    }

    private ContextMenuStrip BuildMenu()
    {
        var menu = new ContextMenuStrip();
        menu.Items.Add(_status);
        menu.Items.Add(new ToolStripSeparator());
        menu.Items.Add("Settings…", null, (_, _) => OpenSettings());
        menu.Items.Add("Choose local model…", null, (_, _) => ChooseModel());
        menu.Items.Add("Restart local engine", null, (_, _) => StartEngine());
        _copy.Click += (_, _) => CopyTranscript();
        menu.Items.Add(_copy);
        var appearance = new ToolStripMenuItem("Recording colour");
        foreach (OverlayColor color in Enum.GetValues<OverlayColor>())
        {
            var item = new ToolStripMenuItem(color.ToString()) { Checked = color == _preferences.Color };
            item.Click += (_, _) =>
            {
                _preferences = _preferences with { Color = color };
                foreach (ToolStripMenuItem option in appearance.DropDownItems)
                    option.Checked = option == item;
                SavePreferences();
            };
            appearance.DropDownItems.Add(item);
        }
        menu.Items.Add(appearance);
        var particles = new ToolStripMenuItem("Voice particles") { Checked = _preferences.Particles, CheckOnClick = true };
        particles.CheckedChanged += (_, _) =>
        {
            _preferences = _preferences with { Particles = particles.Checked };
            SavePreferences();
        };
        menu.Items.Add(particles);
        var sounds = new ToolStripMenuItem("Cabin Call sounds") { Checked = _preferences.Chimes, CheckOnClick = true };
        sounds.CheckedChanged += (_, _) =>
        {
            _preferences = _preferences with { Chimes = sounds.Checked };
            SavePreferences();
        };
        menu.Items.Add(sounds);
        string guide = Path.Combine(AppContext.BaseDirectory, "Getting Started.html");
        if (File.Exists(guide))
            menu.Items.Add("Getting started", null, (_, _) => OpenGuide(guide));
        menu.Items.Add(new ToolStripSeparator());
        menu.Items.Add("Quit DelphiScribe", null, (_, _) => ExitThread());
        _settings = new SettingsWindow(ModelAction, ChooseModel,
            color => appearance.DropDownItems.OfType<ToolStripMenuItem>().First(item => item.Text == color.ToString()).PerformClick(),
            particles.PerformClick, sounds.PerformClick);
        _settings.ShowModel("Checking installed model…", null, null, true, false);
        return menu;
    }

    private void OpenSettings()
    {
        RefreshPreferences();
        _settings.Show();
        if (_settings.WindowState == FormWindowState.Minimized) _settings.WindowState = FormWindowState.Normal;
        _settings.Activate();
    }

    private void RefreshPreferences() =>
        _settings.ShowPreferences(_preferences.Color, _preferences.Particles, _preferences.Chimes, _status.Text ?? "");

    private async void InitializeModel()
    {
        string legacy = Path.Combine(_data, "models", _model.Filename);
        string? local = _preferences.ModelPath ?? (File.Exists(ManagedModel) ? null : legacy);
        if (local != null && File.Exists(local) && !string.Equals(local, ManagedModel, StringComparison.OrdinalIgnoreCase))
        {
            UseModel(local, verified: false);
            return;
        }
        if (File.Exists(ManagedModel))
        {
            using var job = new CancellationTokenSource();
            _modelJob = job;
            try
            {
                bool valid = await _model.VerifyAsync(ManagedModel, job.Token);
                if (_quitting) return;
                if (valid) { UseModel(ManagedModel, verified: true); return; }
            }
            catch (OperationCanceledException) { return; }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException) { }
            finally { _modelJob = null; }
            _settings.ShowModel("Model verification failed. Download a fresh copy.", "Retry download", null, false, false);
            Status("Model needs attention in Settings");
            OpenSettings();
            return;
        }
        _settings.ShowModel("Download Live English to start dictating offline.", "Download", null, false, false);
        Status("Set up Live English in Settings");
        OpenSettings();
        if (!_preferences.AttemptedDownload)
            ModelAction();
    }

    private async void ModelAction()
    {
        if (_modelJob != null)
        {
            if (_canCancelDownload) _modelJob.Cancel();
            return;
        }
        if (_session != null) return;
        _preferences = _preferences with { AttemptedDownload = true };
        SavePreferences();
        using var job = new CancellationTokenSource();
        _modelJob = job;
        _canCancelDownload = true;
        _settings.ShowModel("Connecting…", "Cancel", 0, true, false);
        try
        {
            var progress = new Progress<int>(percent =>
            {
                if (_modelJob != job || _quitting || job.IsCancellationRequested) return;
                string text = percent == 100 ? "Verifying download…" : $"Downloading · {percent}% of 477 MB";
                _settings.ShowModel(text, "Cancel", percent, true, false);
            });
            await _model.InstallAsync(ManagedModel, progress, job.Token);
            if (_quitting) return;
            _preferences = _preferences with { ModelPath = null };
            SavePreferences();
            UseModel(ManagedModel, verified: true);
        }
        catch (Exception error) when (error is OperationCanceledException or System.Net.Http.HttpRequestException
            or IOException or UnauthorizedAccessException or InvalidDataException)
        {
            if (_quitting) return;
            string message = job.IsCancellationRequested ? "Download cancelled." :
                error is InvalidDataException ? "Model verification failed. Download the model again." :
                "Download failed. Check your connection and free space, then try again.";
            _settings.ShowModel(message, "Retry download", null, false, false);
            Status(message);
        }
        finally { _modelJob = null; _canCancelDownload = false; }
    }

    private void UseModel(string path, bool verified)
    {
        _activeModel = path;
        _settings.ShowModel(verified ? "✓ Downloaded" : $"Local file · {Path.GetFileName(path)}", null, null, false, verified);
        StartEngine();
    }

    private void ChooseModel()
    {
        if (_session is not null || _modelJob is not null)
            return;
        using var dialog = new OpenFileDialog
        {
            Title = "Choose a local Parakeet Unified English model",
            Filter = "GGUF model (*.gguf)|*.gguf",
            CheckFileExists = true,
            Multiselect = false
        };
        if (dialog.ShowDialog() != DialogResult.OK)
            return;

        _preferences = _preferences with { ModelPath = dialog.FileName };
        SavePreferences();
        if (string.Equals(dialog.FileName, ManagedModel, StringComparison.OrdinalIgnoreCase)) InitializeModel();
        else UseModel(dialog.FileName, verified: false);
    }

    private void StartEngine()
    {
        if (_session is not null || _shortcut is null)
            return;
        _timeout.Stop();
        _ready = false;
        _engine?.Dispose();
        _engine = null;
        string? model = _activeModel;
        if (!File.Exists(model))
        {
            Status("Open Settings to set up your speech model.", notify: true);
            return;
        }

        Status("Loading the local model…");
        try
        {
            EngineClient? client = null;
            client = new EngineClient(model, @event =>
            {
                try
                {
                    _dispatcher.BeginInvoke(() =>
                    {
                        if (!_quitting && client == _engine)
                            EngineMessage(@event);
                    });
                }
                catch (InvalidOperationException)
                {
                    // The message pump has gone away.
                }
            });
            _engine = client;
            SetTimeout(90_000);
        }
        catch (Exception error) when (error is System.ComponentModel.Win32Exception or InvalidOperationException or IOException)
        {
            Status("Couldn’t start the local engine. Check the model and bundled runtime.", notify: true);
        }
    }

    private void StartDictation(FocusTarget target)
    {
        if (!_ready || _session is not null || !target.MatchesCurrent())
            return;
        _nextId = _nextId == uint.MaxValue ? 1 : _nextId + 1;
        var session = new Dictation(_nextId, target);
        if (_engine?.Send("start", session.Id) != true)
        {
            EngineUnavailable("Couldn’t start transcription.");
            return;
        }

        _session = session;
        try
        {
            _microphone.Start();
            _overlay.Show(target, _preferences.Color, _preferences.Particles);
            Status("Listening · release F8 to finish");
            PlayChime("start");
        }
        catch (InvalidOperationException error)
        {
            CancelDictation();
            Status(error.Message, notify: true);
        }
    }

    private void RecordAudio(ArraySegment<byte> bytes)
    {
        if (_session is not { Cancelled: false } active)
            return;
        if (_engine?.SendAudio(active.Id, bytes) != true)
        {
            EngineUnavailable("The local engine stopped accepting microphone audio.");
            return;
        }

        var samples = bytes.AsSpan();
        double squares = 0;
        for (int index = 0; index < samples.Length; index += 2)
        {
            double sample = BinaryPrimitives.ReadInt16LittleEndian(samples[index..]) / 32768.0;
            squares += sample * sample;
        }
        _overlay.Audio((float)Math.Sqrt(squares / (samples.Length / 2)) * 8);
    }

    private void ReleaseShortcut()
    {
        if (_session is not { Released: false } active)
            return;
        active.Released = true;
        _overlay.Process();
        Status("Finishing dictation…");
        _microphone.Stop(true);
    }

    private void FinishAudio()
    {
        if (_session is not { Cancelled: false } active)
            return;
        active.Released = true;
        PlayChime("stop");
        if (_engine?.Send("finish", active.Id) != true)
        {
            EngineUnavailable("Couldn’t finish transcription.");
            return;
        }

        SetTimeout(30_000);
    }

    private void CaptureFailed(string message)
    {
        if (_session is { } active)
        {
            active.Released = true;
            active.CaptureIssue = true;
            _overlay.Process();
            SetTimeout(30_000);
        }

        Status(message, notify: true);
    }

    private void CancelDictation()
    {
        if (_session is not { Cancelled: false } active)
            return;
        active.Released = true;
        active.Cancelled = true;
        _overlay.Hide();
        _microphone.Stop(false);
        if (_engine?.Send("cancel", active.Id) != true)
        {
            EngineUnavailable("The local engine disconnected.");
            return;
        }

        Status("Cancelling…");
        SetTimeout(10_000);
    }

    private void SuppressAfterFocusChange(nint destination)
    {
        if (_session is not { } active || destination == active.Target.Window)
            return;
        active.Blocked = true;
        _overlay.Hide();
    }

    private void EngineMessage(EngineEvent message)
    {
        switch (message.Kind)
        {
            case "ready":
                _timeout.Stop();
                _ready = true;
                Status("Ready · hold F8 to dictate");
                return;
            case "disconnected":
                EngineUnavailable(message.Message ?? "The local engine disconnected.");
                return;
            case "error":
                if (message.Id is null || _session?.Id == message.Id)
                    EngineUnavailable(message.Message ?? "Couldn’t transcribe with the local model.");
                return;
        }

        if (_session is not { } active || active.Id != message.Id)
            return;
        switch (message.Kind)
        {
            case "text" when !active.Cancelled:
                Remember(message.Full);
                if (!active.Blocked && !TextInsertion.Insert(active.Target, message.Delta ?? ""))
                {
                    active.Blocked = true;
                    _overlay.Hide();
                }
                break;
            case "finished":
                if (!active.Cancelled)
                    Remember(message.Text);
                Complete(active.Blocked || message.NeedsRecovery || active.CaptureIssue);
                break;
            case "cancelled":
                Complete(false);
                break;
        }
    }

    private void Complete(bool mayNeedRecovery)
    {
        _timeout.Stop();
        _session = null;
        _overlay.Hide();
        Status(mayNeedRecovery && _last.Length > 0 ? "Transcript available to copy" : "Ready · hold F8 to dictate",
            notify: mayNeedRecovery);
    }

    private void EngineUnavailable(string message)
    {
        _timeout.Stop();
        _ready = false;
        _session = null;
        _microphone.Stop(false);
        _overlay.Hide();
        _engine?.Dispose();
        _engine = null;
        Status($"{message} Restart the engine from the notification area.", notify: true);
    }

    private void SetTimeout(int milliseconds)
    {
        _timeout.Stop();
        _timeout.Interval = milliseconds;
        _timeout.Start();
    }

    private void TimedOut() => EngineUnavailable("The local engine did not respond.");

    private void Remember(string? text)
    {
        if (string.IsNullOrWhiteSpace(text))
            return;
        _last = text;
        _copy.Enabled = true;
    }

    private void CopyTranscript()
    {
        if (_last.Length == 0)
            return;
        try
        {
            Clipboard.SetText(_last);
            Status("Transcript copied", notify: true);
        }
        catch (ExternalException)
        {
            Status("Clipboard is in use. Try copying again.", notify: true);
        }
    }

    private void OpenGuide(string path)
    {
        try
        {
            using Process? viewer = Process.Start(new ProcessStartInfo(path) { UseShellExecute = true });
        }
        catch (System.ComponentModel.Win32Exception)
        {
            Status("Open Getting Started.html from the DelphiScribe folder.", notify: true);
        }
    }

    private void Status(string text, bool notify = false)
    {
        _status.Text = text;
        RefreshPreferences();
        string tip = $"DelphiScribe · {text}";
        _tray.Text = tip.Length > 63 ? tip[..60] + "…" : tip;
        if (notify)
            _tray.ShowBalloonTip(3500, "DelphiScribe", text, ToolTipIcon.Info);
    }

    private void PlayChime(string part)
    {
        if (!_preferences.Chimes)
            return;

        string file = Path.Combine(AppContext.BaseDirectory, "sounds", $"cabin-call-{part}.wav");
        if (File.Exists(file))
            NativeSound.PlaySound(file, 0, 0x00020003);
    }

    private Preferences LoadPreferences()
    {
        try
        {
            return JsonSerializer.Deserialize<Preferences>(File.ReadAllText(Path.Combine(_data, "settings.json"))) ??
                new Preferences(null, OverlayColor.Ice, false, true);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or JsonException)
        {
            return new Preferences(null, OverlayColor.Ice, false, true);
        }
    }

    private void SavePreferences()
    {
        RefreshPreferences();
        string destination = Path.Combine(_data, "settings.json");
        string temporary = Path.Combine(_data, "settings." + Guid.NewGuid().ToString("N") + ".tmp");
        try
        {
            Directory.CreateDirectory(_data);
            File.WriteAllText(temporary, JsonSerializer.Serialize(_preferences));
            File.Move(temporary, destination, overwrite: true);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            Status("Couldn’t save settings. Check access to the DelphiScribe folder.", notify: true);
        }
        finally
        {
            try { File.Delete(temporary); }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException) { }
        }
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing && !_quitting)
        {
            _quitting = true;
            _session = null;
            _modelJob?.Cancel();
            _settings.Dispose();
            _timeout.Dispose();
            _shortcut?.Dispose();
            _microphone.Dispose();
            _overlay.Dispose();
            _engine?.Dispose();
            _tray.Visible = false;
            _tray.ContextMenuStrip?.Dispose();
            _tray.Dispose();
            _dispatcher.Dispose();
        }
        base.Dispose(disposing);
    }

    private sealed record Preferences(string? ModelPath, OverlayColor Color, bool Particles, bool Chimes, bool AttemptedDownload = false);

    private sealed class Dictation(uint id, FocusTarget target)
    {
        internal readonly uint Id = id;
        internal readonly FocusTarget Target = target;
        internal bool Released, Blocked, Cancelled, CaptureIssue;
    }

    private static class NativeSound
    {
        [DllImport("winmm.dll", CharSet = CharSet.Unicode)]
        [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool PlaySound(string sound, nint module, uint flags);
    }
}
