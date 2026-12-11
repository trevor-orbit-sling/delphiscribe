namespace DelphiScribe;

internal sealed class SettingsWindow : Form
{
    private readonly Label _model = new() { AutoSize = true, MaximumSize = new Size(465, 0) };
    private readonly Label _engine = new() { AutoSize = true, MaximumSize = new Size(465, 0) };
    private readonly ProgressBar _progress = new() { Width = 420, Height = 9, AccessibleName = "Model download progress" };
    private readonly Button _action = new() { AutoSize = true };
    private readonly Button _choose = new() { Text = "Choose local file…", AutoSize = true };
    private readonly ComboBox _color = new() { DropDownStyle = ComboBoxStyle.DropDownList, AccessibleName = "Recording colour" };
    private readonly CheckBox _particles = new() { Text = "Voice particles", AutoSize = true };
    private readonly CheckBox _sounds = new() { Text = "Recording sounds", AutoSize = true };
    private bool _refreshing;

    internal SettingsWindow(Action modelAction, Action choose, Action<OverlayColor> colorChanged,
        Action particlesChanged, Action soundsChanged)
    {
        Text = "DelphiScribe Settings";
        Icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath);
        AutoScaleMode = AutoScaleMode.Font;
        StartPosition = FormStartPosition.CenterScreen;
        ClientSize = new Size(545, 475);
        MinimumSize = new Size(485, 430);
        var page = new FlowLayoutPanel {
            Dock = DockStyle.Fill, AutoScroll = true, FlowDirection = FlowDirection.TopDown,
            WrapContents = false, Padding = new Padding(20, 12, 20, 18)
        };
        Controls.Add(page);
        void Heading(string text) => page.Controls.Add(new Label {
            Text = text, AutoSize = true, Font = new Font(Font.FontFamily, 12, FontStyle.Bold),
            Margin = new Padding(3, 14, 3, 5)
        });
        Heading("Speech model");
        page.Controls.Add(new Label { Text = "Parakeet Unified English  ·  477 MB", AutoSize = true });
        page.Controls.Add(_model);
        page.Controls.Add(_progress);
        var buttons = new FlowLayoutPanel { AutoSize = true, WrapContents = false };
        buttons.Controls.AddRange([_action, _choose]);
        page.Controls.Add(buttons);
        Heading("Recording");
        page.Controls.Add(new Label { Text = "Hold F8 to dictate. Release to insert your words.", AutoSize = true });
        page.Controls.Add(_engine);
        var colors = new FlowLayoutPanel { AutoSize = true, WrapContents = false };
        colors.Controls.Add(new Label { Text = "Recording colour", AutoSize = true, Anchor = AnchorStyles.Left });
        colors.Controls.Add(_color);
        page.Controls.Add(colors);
        _color.Items.AddRange(Enum.GetValues<OverlayColor>().Cast<object>().ToArray());
        page.Controls.Add(_particles);
        page.Controls.Add(_sounds);
        _action.Click += (_, _) => modelAction();
        _choose.Click += (_, _) => choose();
        _color.SelectionChangeCommitted += (_, _) => colorChanged((OverlayColor)_color.SelectedItem!);
        _particles.CheckedChanged += (_, _) => { if (!_refreshing) particlesChanged(); };
        _sounds.CheckedChanged += (_, _) => { if (!_refreshing) soundsChanged(); };
    }

    internal void ShowPreferences(OverlayColor color, bool particles, bool sounds, string engine)
    {
        _refreshing = true;
        _color.SelectedItem = color;
        _particles.Checked = particles;
        _sounds.Checked = sounds;
        _engine.Text = engine;
        _refreshing = false;
    }

    internal void ShowModel(string message, string? action, int? percent, bool busy, bool verified)
    {
        _model.Text = message;
        _model.ForeColor = verified && !SystemInformation.HighContrast ? Color.DarkGreen : SystemColors.ControlText;
        _progress.Visible = percent.HasValue;
        _progress.Value = percent ?? 0;
        _action.Text = action;
        _action.Visible = action != null;
        _choose.Enabled = !busy;
    }

    protected override void OnFormClosing(FormClosingEventArgs e)
    {
        if (e.CloseReason == CloseReason.UserClosing) { e.Cancel = true; Hide(); }
        base.OnFormClosing(e);
    }
}
