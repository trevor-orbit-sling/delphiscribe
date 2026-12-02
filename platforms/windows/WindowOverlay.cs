using System.Diagnostics;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

namespace DelphiScribe;

internal enum OverlayColor { Ice, Mint, Amber, Orchid, Rainbow }

internal sealed class WindowOverlay : NativeWindow, IDisposable
{
    // The same rim, glow, waveform and waveform-glow colors as the GNOME indicator.
    private static readonly (int R, int G, int B)[,] Colors =
    {
        { (176, 214, 255), (66, 135, 240), (128, 255, 217), (33, 186, 173) },
        { (155, 245, 191), (53, 184, 132), (159, 255, 197), (56, 198, 139) },
        { (255, 211, 133), (216, 129, 44), (255, 222, 158), (237, 151, 53) },
        { (226, 190, 255), (159, 108, 220), (235, 203, 255), (182, 119, 236) }
    };
    private static readonly (int R, int G, int B)[] Spectrum =
    {
        (255, 154, 174), (255, 212, 133), (163, 245, 175), (128, 226, 255),
        (171, 186, 255), (238, 175, 252), (255, 154, 174)
    };
    private readonly System.Windows.Forms.Timer _timer = new() { Interval = 33 };
    private readonly Stopwatch _clock = Stopwatch.StartNew();
    private FocusTarget? _target;
    private Surface? _surface;
    private Rectangle _lastBounds;
    private bool _processing, _visible;
    private byte _lastOpacity;
    private bool? _lastMotion;
    private bool _lastFrameWasMoving;
    private float _level, _displayLevel;
    private long _lastSample;
    private OverlayColor _color;
    private bool _particles;

    internal WindowOverlay()
    {
        const int popup = unchecked((int)0x80000000);
        const int transparent = 0x20, toolWindow = 0x80, topmost = 0x8;
        const int layered = 0x80000, noActivate = 0x08000000;
        CreateHandle(new CreateParams
        {
            Caption = "DelphiScribe recording indicator",
            Style = popup,
            ExStyle = transparent | toolWindow | topmost | layered | noActivate
        });
        _timer.Tick += (_, _) => Draw();
    }

    internal void Show(FocusTarget target, OverlayColor color, bool particles)
    {
        _target = target;
        _color = color;
        _particles = particles;
        _processing = false;
        _level = _displayLevel = 0;
        _lastSample = 0;
        Draw();
        _timer.Start();
    }

    internal void Process()
    {
        _processing = true;
        _level = _displayLevel = 0;
        Draw();
    }

    internal void Audio(float amplitude)
    {
        _level = Math.Clamp(amplitude, 0, 1);
        _lastSample = _clock.ElapsedMilliseconds;
    }

    internal void Hide()
    {
        _timer.Stop();
        _target = null;
        Conceal();
    }

    private void Conceal()
    {
        if (_visible)
            Native.ShowWindow(Handle, 0);
        _visible = false;
    }

    private void Draw()
    {
        if (_target is not { } target || !target.IsForegroundWindow())
        {
            Hide();
            return;
        }

        Rectangle targetBounds = target.Bounds();
        if (targetBounds.Width < 24 || targetBounds.Height < 24 ||
            (long)targetBounds.Width * targetBounds.Height > 35_000_000)
        {
            Conceal();
            return;
        }

        float scale = Math.Max(96u, Native.GetDpiForWindow(target.Window)) / 96f;
        int margin = (int)MathF.Ceiling(13 * scale);
        Rectangle outer = Rectangle.Inflate(targetBounds, margin, margin);
        const uint getClientAreaAnimation = 0x1042;
        bool motion = !_processing && !SystemInformation.HighContrast &&
            Native.SystemParametersInfo(getClientAreaAnimation, 0, out bool animationsEnabled, 0) && animationsEnabled;
        byte opacity = _processing ? (byte)152 : (byte)255;
        if (motion)
        {
            float targetLevel = _clock.ElapsedMilliseconds - _lastSample < 130 ? _level : 0;
            _displayLevel = _displayLevel * 0.66f + targetLevel * 0.34f;
            if (_displayLevel < 0.008f)
                _displayLevel = 0;
        }
        else
        {
            _displayLevel = 0;
        }

        bool animatedFrame = _displayLevel > 0;
        if (_visible && outer == _lastBounds && _lastMotion == motion && _lastOpacity == opacity &&
            !animatedFrame && !_lastFrameWasMoving)
            return;

        try
        {
            if (_surface?.Size != outer.Size)
            {
                _surface?.Dispose();
                _surface = new Surface(outer.Size);
            }

            using (Graphics graphics = Graphics.FromImage(_surface.Bitmap))
            {
                graphics.Clear(Color.Transparent);
                graphics.SmoothingMode = SmoothingMode.AntiAlias;
                Paint(graphics, outer.Size, margin, scale, motion);
            }
            var destination = new Point(outer.X, outer.Y);
            var origin = Point.Empty;
            Size size = outer.Size;
            var blend = new Native.BlendFunction { Alpha = opacity, Format = 1 };
            if (!Native.UpdateLayeredWindow(Handle, 0, ref destination, ref size, _surface.Dc, ref origin, 0, ref blend, 2))
            {
                Conceal();
                return;
            }

            if (!_visible)
                Native.ShowWindow(Handle, Native.ShowNoActivate);
            _lastBounds = outer;
            _lastMotion = motion;
            _lastOpacity = opacity;
            _lastFrameWasMoving = animatedFrame;
            _visible = true;
        }
        catch (Exception error) when (error is ExternalException or ArgumentException or OutOfMemoryException)
        {
            Hide();
        }
    }

    private void Paint(Graphics graphics, Size size, int margin, float scale, bool motion)
    {
        float inset = margin + 1.2f * scale;
        var rim = new RectangleF(inset, inset, size.Width - 2 * inset, size.Height - 2 * inset);
        float center = rim.X + rim.Width / 2;
        float waveWidth = Math.Min(300 * scale, rim.Width * 0.7f);
        using var outline = Rounded(rim, Math.Min(9 * scale, rim.Height / 8));
        using Brush accent = Accent(rim, 255, Ink.Rim);

        // Leave a small break for the waveform to become the bottom edge itself.
        GraphicsState saved = graphics.Save();
        if (motion)
        {
            using var clip = new Region(new Rectangle(Point.Empty, size));
            clip.Exclude(new RectangleF(center - waveWidth / 2, rim.Bottom - 10 * scale, waveWidth, 20 * scale));
            graphics.SetClip(clip, CombineMode.Intersect);
        }

        for (int index = 5; index >= 1; index--)
        {
            using Brush glow = Accent(rim, 8 + (5 - index) * 4, Ink.RimGlow);
            using var pen = new Pen(glow, index * 3.6f * scale);
            graphics.DrawPath(pen, outline);
        }
        using (var core = new Pen(accent, 1.8f * scale))
            graphics.DrawPath(core, outline);
        graphics.Restore(saved);

        if (!motion)
            return;

        PointF[] wave = new PointF[65];
        double time = _clock.Elapsed.TotalSeconds;
        for (int index = 0; index < wave.Length; index++)
        {
            float fraction = index / (wave.Length - 1f);
            double envelope = Math.Pow(Math.Sin(fraction * Math.PI), 1.6);
            double variation = Math.Sin(fraction * 3 * 2 * Math.PI - time * 9.0);
            wave[index] = new PointF(
                center + (fraction - .5f) * waveWidth,
                rim.Bottom - (float)(envelope * variation) * _displayLevel * 24 * scale);
        }
        using Brush trace = Accent(rim, 255, Ink.Trace);
        using Brush waveGlow = Accent(rim, 48, Ink.TraceGlow);
        using (var glow = new Pen(waveGlow, 7 * scale))
            graphics.DrawLines(glow, wave);
        using (var line = new Pen(trace, 1.8f * scale))
            graphics.DrawLines(line, wave);

        if (_particles && _displayLevel > 0.13f)
        {
            for (int index = 0; index < 8; index++)
            {
                float progress = (float)((time * 1.5 + index * .317) % 1);
                float x = center + MathF.Sin(index * 38f) * waveWidth * .38f + 6 * scale * progress;
                float y = rim.Bottom - (5 + 27 * progress) * scale * _displayLevel;
                float radius = (1 + index % 3 * .35f) * scale;
                int alpha = (int)((1 - progress) * _displayLevel * 180);
                using Brush particle = Accent(rim, alpha, Ink.Trace);
                graphics.FillEllipse(particle, x - radius, y - radius, radius * 2, radius * 2);
            }
        }
    }

    private Brush Accent(RectangleF bounds, int opacity, Ink ink)
    {
        if (SystemInformation.HighContrast)
            return new SolidBrush(Color.FromArgb(opacity, SystemColors.Highlight));

        if (_color != OverlayColor.Rainbow)
        {
            int index = Math.Clamp((int)_color, 0, Colors.GetLength(0) - 1);
            var (red, green, blue) = Colors[index, (int)ink];
            return new SolidBrush(Color.FromArgb(opacity, red, green, blue));
        }

        Color first = Color.FromArgb(opacity, 255, 154, 174);
        return new LinearGradientBrush(bounds, first, first, 0f)
        {
            InterpolationColors = new ColorBlend
            {
                Colors = Spectrum.Select(color => Color.FromArgb(opacity, color.R, color.G, color.B)).ToArray(),
                Positions = Enumerable.Range(0, Spectrum.Length).Select(index => index / (Spectrum.Length - 1f)).ToArray()
            }
        };
    }

    private enum Ink { Rim, RimGlow, Trace, TraceGlow }

    private static GraphicsPath Rounded(RectangleF box, float radius)
    {
        var path = new GraphicsPath();
        float diameter = radius * 2;
        path.AddArc(box.Left, box.Top, diameter, diameter, 180, 90);
        path.AddArc(box.Right - diameter, box.Top, diameter, diameter, 270, 90);
        path.AddArc(box.Right - diameter, box.Bottom - diameter, diameter, diameter, 0, 90);
        path.AddArc(box.Left, box.Bottom - diameter, diameter, diameter, 90, 90);
        path.CloseFigure();
        return path;
    }

    protected override void WndProc(ref Message message)
    {
        if (message.Msg == Native.HoverHitTest)
            message.Result = -1;
        else if (message.Msg == Native.MouseActivate)
            message.Result = (nint)Native.MouseNoActivate;
        else
            base.WndProc(ref message);
    }

    public void Dispose()
    {
        _timer.Dispose();
        _surface?.Dispose();
        DestroyHandle();
    }

    private sealed class Surface : IDisposable
    {
        private readonly nint _section, _original;
        internal nint Dc { get; }
        internal Bitmap Bitmap { get; }
        internal Size Size { get; }

        internal Surface(Size size)
        {
            Size = size;
            nint screen = Native.GetDC(0);
            if (screen == 0)
                throw new ExternalException("Couldn’t open the display.");
            try
            {
                Dc = Native.CreateCompatibleDC(screen);
                if (Dc == 0)
                    throw new ExternalException("Couldn’t create the overlay surface.");
                var info = new Native.BitmapInfo
                {
                    HeaderSize = (uint)Marshal.SizeOf<Native.BitmapInfo>(),
                    Width = size.Width,
                    Height = -size.Height,
                    Planes = 1,
                    BitCount = 32
                };
                _section = Native.CreateDIBSection(screen, in info, 0, out nint bits, 0, 0);
                if (_section == 0 || bits == 0)
                    throw new ExternalException("Couldn’t allocate the overlay surface.");
                _original = Native.SelectObject(Dc, _section);
                if (_original == 0 || _original == -1)
                    throw new ExternalException("Couldn’t select the overlay surface.");
                Bitmap = new Bitmap(size.Width, size.Height, size.Width * 4, PixelFormat.Format32bppPArgb, bits);
            }
            catch
            {
                Dispose();
                throw;
            }
            finally
            {
                Native.ReleaseDC(0, screen);
            }
        }

        public void Dispose()
        {
            Bitmap?.Dispose();
            if (_original != 0 && _original != -1)
                Native.SelectObject(Dc, _original);
            if (_section != 0)
                Native.DeleteObject(_section);
            if (Dc != 0)
                Native.DeleteDC(Dc);
        }
    }
}
