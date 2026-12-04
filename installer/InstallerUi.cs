using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Windows.Forms;
using Microsoft.Win32;

[assembly: AssemblyVersion("2.1.0.0")]
[assembly: AssemblyFileVersion("2.1.0.0")]
[assembly: AssemblyInformationalVersion("2.1.0")]
[assembly: AssemblyProduct("Cursor Trail")]

namespace CursorTrailInstaller
{
    internal static class UiKit
    {
        public static readonly Color Background = Color.FromArgb(25, 27, 30);
        public static readonly Color Surface = Color.FromArgb(20, 22, 25);
        public static readonly Color Surface2 = Color.FromArgb(45, 47, 51);
        public static readonly Color Border = Color.FromArgb(58, 62, 68);
        public static readonly Color Text = Color.FromArgb(241, 242, 244);
        public static readonly Color MutedText = Color.FromArgb(178, 183, 193);
        public static readonly Color AccentBlue = Color.FromArgb(133, 207, 238);

        public static Font Segoe(float size, FontStyle style)
        {
            return new Font("Segoe UI", size, style);
        }

        public static Label MakeLabel(string text, float size, FontStyle style, Color color, Point location, Size sizeValue)
        {
            return new GlassLabel
            {
                Text = text,
                Font = Segoe(size, style),
                ForeColor = color,
                BackColor = Color.Transparent,
                UseCompatibleTextRendering = true,
                Location = location,
                Size = sizeValue
            };
        }

        public static Icon LoadWindowIcon()
        {
            try
            {
                var stream = Assembly.GetExecutingAssembly().GetManifestResourceStream("CursorTrail.Icon.ico");
                if (stream != null) return new Icon(stream, 256, 256);
                return Icon.ExtractAssociatedIcon(Assembly.GetExecutingAssembly().Location);
            }
            catch
            {
                return SystemIcons.Application;
            }
        }

        public static Image LoadLogoImage()
        {
            var assembly = Assembly.GetExecutingAssembly();
            var resourceName = assembly.GetManifestResourceNames()
                .FirstOrDefault(name => name.EndsWith("Logo.png", StringComparison.OrdinalIgnoreCase));
            if (resourceName == null)
            {
                return LoadWindowIcon().ToBitmap();
            }

            using (var stream = assembly.GetManifestResourceStream(resourceName))
            {
                return new Bitmap(stream);
            }
        }

        public static GraphicsPath RoundRect(Rectangle bounds, int radius)
        {
            var path = new GraphicsPath();
            radius = Math.Max(0, Math.Min(radius, Math.Min(bounds.Width, bounds.Height) / 2));
            if (radius == 0)
            {
                path.AddRectangle(bounds);
                return path;
            }

            var diameter = radius * 2;
            var arc = new Rectangle(bounds.Location, new Size(diameter, diameter));

            path.AddArc(arc, 180, 90);
            arc.X = bounds.Right - diameter;
            path.AddArc(arc, 270, 90);
            arc.Y = bounds.Bottom - diameter;
            path.AddArc(arc, 0, 90);
            arc.X = bounds.Left;
            path.AddArc(arc, 90, 90);
            path.CloseFigure();
            return path;
        }

        [StructLayout(LayoutKind.Sequential)] private struct NativeRect { public int Left, Top, Right, Bottom; }
        [StructLayout(LayoutKind.Sequential)] private struct Margins { public int Left, Right, Top, Bottom; }
        [DllImport("user32.dll")] private static extern int FillRect(IntPtr dc, ref NativeRect rect, IntPtr brush);
        [DllImport("gdi32.dll")] private static extern IntPtr GetStockObject(int index);
        [DllImport("gdi32.dll")] private static extern IntPtr CreateSolidBrush(uint color);
        [DllImport("gdi32.dll")] private static extern bool DeleteObject(IntPtr obj);
        [DllImport("gdi32.dll")] private static extern IntPtr SelectObject(IntPtr dc, IntPtr obj);
        [DllImport("uxtheme.dll")] private static extern int BufferedPaintInit();
        [DllImport("uxtheme.dll")] private static extern IntPtr BeginBufferedPaint(IntPtr dc, ref NativeRect rect, int format, IntPtr parameters, out IntPtr bufferDc);
        [DllImport("uxtheme.dll")] private static extern int EndBufferedPaint(IntPtr paint, bool update);
        [DllImport("uxtheme.dll")] private static extern int BufferedPaintSetAlpha(IntPtr paint, ref NativeRect rect, byte alpha);
        [DllImport("uxtheme.dll", CharSet = CharSet.Unicode)] private static extern IntPtr OpenThemeData(IntPtr hwnd, string classes);
        [DllImport("uxtheme.dll")] private static extern int CloseThemeData(IntPtr theme);
        [DllImport("uxtheme.dll", CharSet = CharSet.Unicode)] private static extern int DrawThemeTextEx(IntPtr theme, IntPtr dc, int part, int state, string text, int count, uint flags, ref NativeRect rect, ref TextOptions options);
        [StructLayout(LayoutKind.Sequential)] private struct NativePoint { public int X, Y; }
        [StructLayout(LayoutKind.Sequential)] private struct TextOptions {
            public uint Size, Flags, TextColor, BorderColor, ShadowColor;
            public int ShadowType; public NativePoint ShadowOffset;
            public int BorderSize, FontProperty, ColorProperty, State, Overlay, GlowSize;
            public IntPtr Callback, Parameter;
        }
        static UiKit() { BufferedPaintInit(); }
        private static uint ColorRef(Color c) { return (uint)(c.R | (c.G << 8) | (c.B << 16)); }
        public static void PaintOpaque(Graphics graphics, Rectangle bounds, Color color)
        {
            var rect = new NativeRect { Left = bounds.Left, Top = bounds.Top, Right = bounds.Right, Bottom = bounds.Bottom };
            var target = graphics.GetHdc();
            try {
                IntPtr dc; var paint = BeginBufferedPaint(target, ref rect, 2, IntPtr.Zero, out dc);
                if (paint == IntPtr.Zero) return;
                var brush = CreateSolidBrush(ColorRef(color)); FillRect(dc, ref rect, brush); DeleteObject(brush);
                BufferedPaintSetAlpha(paint, ref rect, 255); EndBufferedPaint(paint, true);
            } finally { graphics.ReleaseHdc(target); }
        }
        [DllImport("dwmapi.dll")] private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int value, int size);
        [DllImport("dwmapi.dll")] private static extern int DwmExtendFrameIntoClientArea(IntPtr hwnd, ref Margins margins);
        [StructLayout(LayoutKind.Sequential)] private struct Accent { public int State, Flags; public uint Color; public int Animation; }
        [StructLayout(LayoutKind.Sequential)] private struct CompositionAttribute { public int Attribute; public IntPtr Data; public IntPtr Size; }
        [DllImport("user32.dll")] private static extern int SetWindowCompositionAttribute(IntPtr hwnd, ref CompositionAttribute data);

        public static void PaintGlass(Graphics graphics, Rectangle bounds)
        {
            var rect = new NativeRect { Left = bounds.Left, Top = bounds.Top, Right = bounds.Right, Bottom = bounds.Bottom };
            var dc = graphics.GetHdc();
            try {
                IntPtr bufferDc; var paint = BeginBufferedPaint(dc, ref rect, 2, IntPtr.Zero, out bufferDc);
                if (paint == IntPtr.Zero) { FillRect(dc, ref rect, GetStockObject(4)); return; }
                // Premultiplied neutral tint over the live compositor material.
                var brush = CreateSolidBrush(ColorRef(Color.FromArgb(15, 16, 18)));
                FillRect(bufferDc, ref rect, brush); DeleteObject(brush);
                BufferedPaintSetAlpha(paint, ref rect, 155);
                EndBufferedPaint(paint, true);
            }
            finally { graphics.ReleaseHdc(dc); }
        }
        public static void PaintLabel(Label label, Graphics graphics)
        {
            var rect = new NativeRect { Right = label.Width, Bottom = label.Height };
            var target = graphics.GetHdc();
            try {
                IntPtr dc; var paint = BeginBufferedPaint(target, ref rect, 2, IntPtr.Zero, out dc);
                if (paint == IntPtr.Zero) return;
                var parent = label.Parent;
                var shell = parent as InstallerShellForm;
                var background = parent is HeaderPanel ? Surface2 : (parent == null ? Background : parent.BackColor);
                bool glass = shell != null && shell.GlassEnabled;
                var color = glass ? Color.FromArgb(15,16,18) : background;
                var brush = CreateSolidBrush(ColorRef(color)); FillRect(dc, ref rect, brush); DeleteObject(brush);
                BufferedPaintSetAlpha(paint, ref rect, glass ? (byte)155 : (byte)255);
                var font = label.Font.ToHfont(); var previous = SelectObject(dc, font);
                var theme = OpenThemeData(label.Handle, "WINDOW");
                var options = new TextOptions { Size = (uint)Marshal.SizeOf(typeof(TextOptions)), Flags = 0x2001, TextColor = ColorRef(label.ForeColor) };
                DrawThemeTextEx(theme, dc, 0, 0, label.Text, -1, 0x810, ref rect, ref options);
                CloseThemeData(theme); SelectObject(dc, previous); DeleteObject(font);
                EndBufferedPaint(paint, true);
            } finally { graphics.ReleaseHdc(target); }
        }
        public static bool ApplyBackdrop(Form form)
        {
            using (var key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"))
                if (SystemInformation.HighContrast || (key != null && Convert.ToInt32(key.GetValue("EnableTransparency", 1)) == 0)) return false;
            var margins = new Margins { Left = -1, Right = -1, Top = -1, Bottom = -1 };
            DwmExtendFrameIntoClientArea(form.Handle, ref margins);
            int dark = 1, round = 2, border = -2, acrylic = 3;
            DwmSetWindowAttribute(form.Handle, 20, ref dark, 4);
            DwmSetWindowAttribute(form.Handle, 33, ref round, 4);
            DwmSetWindowAttribute(form.Handle, 34, ref border, 4);
            if (DwmSetWindowAttribute(form.Handle, 38, ref acrylic, 4) == 0) return true;
            // Windows 10 compatibility path. No desktop capture or software blur.
            var accent = new Accent { State = 4, Flags = 2, Color = 0x991e1b19 };
            var memory = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(Accent)));
            try {
                Marshal.StructureToPtr(accent, memory, false);
                var attr = new CompositionAttribute { Attribute = 19, Data = memory, Size = (IntPtr)Marshal.SizeOf(typeof(Accent)) };
                return SetWindowCompositionAttribute(form.Handle, ref attr) != 0;
            } catch (EntryPointNotFoundException) { return false; }
            finally { Marshal.FreeHGlobal(memory); }
        }

        public static void AttachDrag(Control control, Form form)
        {
            var isDragging = false;
            var dragStart = Point.Empty;

            control.MouseDown += delegate(object sender, MouseEventArgs e)
            {
                if (e.Button != MouseButtons.Left)
                {
                    return;
                }

                isDragging = true;
                dragStart = e.Location;
            };

            control.MouseMove += delegate(object sender, MouseEventArgs e)
            {
                if (!isDragging)
                {
                    return;
                }

                var screenPoint = control.PointToScreen(e.Location);
                form.Location = new Point(screenPoint.X - dragStart.X, screenPoint.Y - dragStart.Y);
            };

            control.MouseUp += delegate
            {
                isDragging = false;
            };
        }

        public static void PaintParentBackground(Control control, PaintEventArgs e)
        {
            var shell = control.Parent as InstallerShellForm;
            if (shell != null && shell.GlassEnabled) { PaintGlass(e.Graphics, control.ClientRectangle); return; }
            var color = control.Parent != null ? control.Parent.BackColor : Background;
            using (var brush = new SolidBrush(color))
            {
                e.Graphics.FillRectangle(brush, control.ClientRectangle);
            }
        }
    }

    internal sealed class GlassLabel : Label
    {
        protected override void OnPaintBackground(PaintEventArgs e) { }
        protected override void OnPaint(PaintEventArgs e) { UiKit.PaintLabel(this, e.Graphics); }
    }

    internal sealed class OpaquePanel : Panel
    {
        protected override void OnPaintBackground(PaintEventArgs e) { UiKit.PaintOpaque(e.Graphics, ClientRectangle, BackColor); }
    }
    internal sealed class OpaqueTextBox : TextBox
    {
        [DllImport("user32.dll")] private static extern bool SetLayeredWindowAttributes(IntPtr hwnd, uint color, byte alpha, uint flags);
        protected override CreateParams CreateParams
        {
            get { var cp = base.CreateParams; cp.ExStyle |= 0x00080000; return cp; }
        }
        protected override void OnHandleCreated(EventArgs e)
        {
            base.OnHandleCreated(e);
            // Keep native editing, selection and caret in an opaque child surface.
            // Otherwise GDI's zero-alpha updates expose the parent's Acrylic.
            SetLayeredWindowAttributes(Handle, 0, 255, 2);
        }
    }

    internal class InstallerShellForm : Form
    {
        [StructLayout(LayoutKind.Sequential)] private struct NativeStyle { public uint OldStyle, NewStyle; }
        public bool GlassEnabled { get; private set; }
        private Panel titleBar;

        protected InstallerShellForm()
        {
            AutoScaleDimensions = new SizeF(96F, 96F);
            AutoScaleMode = AutoScaleMode.Dpi;
            BackColor = UiKit.Background;
            Font = UiKit.Segoe(10F, FontStyle.Regular);
            FormBorderStyle = FormBorderStyle.None;
            StartPosition = FormStartPosition.CenterScreen;
            DoubleBuffered = false;
            Icon = UiKit.LoadWindowIcon();
        }

        protected void BuildChrome(string title)
        {
            titleBar = new OpaquePanel
            {
                Location = new Point(1, 1),
                Size = new Size(ClientSize.Width - 2, 42),
                BackColor = UiKit.Surface,
                Anchor = AnchorStyles.Top | AnchorStyles.Left | AnchorStyles.Right
            };
            Controls.Add(titleBar);
            UiKit.AttachDrag(titleBar, this);

            var titleLogo = new LogoView
            {
                Image = UiKit.LoadLogoImage(),
                Location = new Point(14, 10),
                Size = new Size(22, 22)
            };
            titleBar.Controls.Add(titleLogo);

            var titleLabel = UiKit.MakeLabel(title, 9.5F, FontStyle.Regular, UiKit.Text, new Point(42, 11), new Size(360, 20));
            titleBar.Controls.Add(titleLabel);
            UiKit.AttachDrag(titleLabel, this);

            var close = new WindowButton("x")
            {
                Location = new Point(titleBar.Width - 42, 5),
                Anchor = AnchorStyles.Top | AnchorStyles.Right
            };
            close.Click += delegate { Close(); };
            titleBar.Controls.Add(close);

            var minimize = new WindowButton("-")
            {
                Location = new Point(titleBar.Width - 78, 5),
                Anchor = AnchorStyles.Top | AnchorStyles.Right
            };
            minimize.Click += delegate { WindowState = FormWindowState.Minimized; };
            titleBar.Controls.Add(minimize);
        }

        protected override void OnShown(EventArgs e)
        {
            base.OnShown(e);
            GlassEnabled = UiKit.ApplyBackdrop(this);
            Invalidate(true);
        }

        protected override void OnResize(EventArgs e)
        {
            base.OnResize(e);
            if (IsHandleCreated) { GlassEnabled = UiKit.ApplyBackdrop(this); Invalidate(); }
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            base.OnPaint(e);
        }
        protected override void OnPaintBackground(PaintEventArgs e)
        {
            if (GlassEnabled) UiKit.PaintGlass(e.Graphics, ClientRectangle);
            else base.OnPaintBackground(e);
        }
        protected override CreateParams CreateParams
        {
            get { var cp = base.CreateParams; cp.Style = (cp.Style | 0x00C40000) & ~0x000B0000; return cp; }
        }
        protected override void WndProc(ref Message m)
        {
            if (m.Msg == 0x007c && m.WParam.ToInt64() == -16) {
                var style = (NativeStyle)Marshal.PtrToStructure(m.LParam, typeof(NativeStyle));
                style.NewStyle = (style.NewStyle | 0x00C40000) & ~0x000B0000u;
                Marshal.StructureToPtr(style, m.LParam, false);
            }
            if (m.Msg == 0x0083 && m.WParam != IntPtr.Zero) { m.Result = IntPtr.Zero; return; }
            base.WndProc(ref m);
            if (m.Msg == 0x0084 && m.Result.ToInt64() >= 10 && m.Result.ToInt64() <= 17) m.Result = (IntPtr)1;
            if (m.Msg == 0x031E && IsHandleCreated) { GlassEnabled = UiKit.ApplyBackdrop(this); Invalidate(true); }
        }
    }

    internal sealed class HeaderPanel : Panel
    {
        public HeaderPanel()
        {
            DoubleBuffered = true;
            BackColor = Color.Transparent;
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            base.OnPaint(e);
            UiKit.PaintParentBackground(this, e);
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            var rect = new Rectangle(0, 0, Width - 1, Height - 1);
            using (var path = UiKit.RoundRect(rect, 20))
            using (var brush = new SolidBrush(UiKit.Surface2))
            using (var pen = new Pen(UiKit.Border))
            {
                e.Graphics.FillPath(brush, path);
                e.Graphics.DrawPath(pen, path);
            }
        }
    }

    internal sealed class LogoView : Control
    {
        public Image Image { get; set; }

        public LogoView()
        {
            DoubleBuffered = true;
            TabStop = false;
            SetStyle(ControlStyles.SupportsTransparentBackColor, true);
            BackColor = Color.Transparent;
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            base.OnPaint(e);
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            e.Graphics.InterpolationMode = InterpolationMode.HighQualityBicubic;
            e.Graphics.PixelOffsetMode = PixelOffsetMode.HighQuality;

            var rect = ClientRectangle;
            if (Image == null)
            {
                return;
            }

            var target = Fit(Image.Size, rect, 0);
            e.Graphics.DrawImage(Image, target);
        }

        private static Rectangle Fit(Size source, Rectangle bounds, int padding)
        {
            var available = new Rectangle(bounds.X + padding, bounds.Y + padding, bounds.Width - padding * 2, bounds.Height - padding * 2);
            var scale = Math.Min((float)available.Width / source.Width, (float)available.Height / source.Height);
            var width = (int)Math.Round(source.Width * scale);
            var height = (int)Math.Round(source.Height * scale);
            return new Rectangle(available.X + (available.Width - width) / 2, available.Y + (available.Height - height) / 2, width, height);
        }
    }

    internal sealed class ProgressView : Control
    {
        private int value;

        public int Value
        {
            get { return value; }
            set
            {
                this.value = Math.Max(0, Math.Min(100, value));
                Invalidate();
            }
        }

        public ProgressView()
        {
            DoubleBuffered = true;
            SetStyle(ControlStyles.SupportsTransparentBackColor, true);
            BackColor = Color.Transparent;
            Height = 16;
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            base.OnPaint(e);
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            var track = new Rectangle(0, 0, Width - 1, Height - 1);
            using (var path = UiKit.RoundRect(track, Height / 2))
            using (var background = new SolidBrush(Color.FromArgb(42, 42, 48)))
            {
                e.Graphics.FillPath(background, path);
            }

            var fillWidth = (int)Math.Round((Width - 1) * (Value / 100.0));
            if (fillWidth <= 0)
            {
                return;
            }

            var fill = new Rectangle(0, 0, fillWidth, Height - 1);
            using (var path = UiKit.RoundRect(fill, Height / 2))
                using (var brush = new SolidBrush(UiKit.AccentBlue))
            {
                e.Graphics.FillPath(brush, path);
            }
        }
    }

    internal sealed class EditablePathField : UserControl
    {
        private bool hovered;
        private readonly TextBox textBox;

        public override string Text
        {
            get { return textBox.Text; }
            set
            {
                textBox.Text = value ?? string.Empty;
            }
        }

        public bool ReadOnly
        {
            get { return textBox.ReadOnly; }
            set
            {
                textBox.ReadOnly = value;
                textBox.ForeColor = value ? Color.FromArgb(150, 150, 158) : UiKit.Text;
                Invalidate();
            }
        }

        public EditablePathField()
        {
            SetStyle(ControlStyles.SupportsTransparentBackColor, true);
            SetStyle(ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer, true);
            BackColor = Color.Transparent;
            Font = UiKit.Segoe(10.2F, FontStyle.Regular);
            Size = new Size(590, 42);

            textBox = new OpaqueTextBox
            {
                BorderStyle = BorderStyle.None,
                BackColor = Color.FromArgb(32, 32, 36),
                ForeColor = UiKit.Text,
                Font = UiKit.Segoe(10.2F, FontStyle.Regular),
                Location = new Point(14, 12),
                Size = new Size(Width - 28, 20),
                TabStop = true
            };
            textBox.MouseEnter += delegate { SetHovered(true); };
            textBox.MouseLeave += delegate { UpdateHoverFromCursor(); };
            textBox.TextChanged += delegate { OnTextChanged(EventArgs.Empty); };
            Controls.Add(textBox);
        }

        protected override void OnMouseEnter(EventArgs e)
        {
            SetHovered(true);
            base.OnMouseEnter(e);
        }

        protected override void OnMouseLeave(EventArgs e)
        {
            UpdateHoverFromCursor();
            base.OnMouseLeave(e);
        }

        protected override void OnClick(EventArgs e)
        {
            textBox.Focus();
            base.OnClick(e);
        }

        protected override void OnEnter(EventArgs e)
        {
            textBox.Focus();
            base.OnEnter(e);
        }

        protected override void OnResize(EventArgs e)
        {
            base.OnResize(e);
            if (textBox == null)
            {
                return;
            }

            textBox.Location = new Point(14, Math.Max(0, (Height - textBox.Height) / 2 + 1));
            textBox.Size = new Size(Math.Max(10, Width - 28), textBox.Height);
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            UiKit.PaintParentBackground(this, e);
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            var rect = new Rectangle(0, 0, Width - 1, Height - 1);
            var fillColor = Enabled
                ? (hovered ? Color.FromArgb(38, 38, 42) : Color.FromArgb(32, 32, 36))
                : Color.FromArgb(27, 27, 31);

            using (var path = UiKit.RoundRect(rect, 12))
            using (var fill = new SolidBrush(fillColor))
            {
                e.Graphics.FillPath(fill, path);
            }

            textBox.BackColor = fillColor;
        }

        protected override void OnPaintBackground(PaintEventArgs pevent)
        {
        }

        private void SetHovered(bool value)
        {
            if (hovered == value)
            {
                return;
            }

            hovered = value;
            Invalidate();
        }

        private void UpdateHoverFromCursor()
        {
            SetHovered(ClientRectangle.Contains(PointToClient(Cursor.Position)));
        }
    }

    internal sealed class RoundedPanel : Panel
    {
        public int Radius { get; set; }
        public Color BorderColor { get; set; }

        public RoundedPanel()
        {
            Radius = 12;
            BorderColor = UiKit.Border;
            BackColor = UiKit.Surface2;
            DoubleBuffered = true;
            SetStyle(ControlStyles.SupportsTransparentBackColor, true);
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            UiKit.PaintParentBackground(this, e);
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            var rect = new Rectangle(0, 0, Width - 1, Height - 1);
            using (var path = UiKit.RoundRect(rect, Radius))
            using (var fill = new SolidBrush(BackColor))
            using (var pen = new Pen(BorderColor))
            {
                e.Graphics.FillPath(fill, path);
                if (BorderColor.A > 0 && BorderColor.ToArgb() != BackColor.ToArgb())
                {
                    e.Graphics.DrawPath(pen, path);
                }
            }
        }

        protected override void OnPaintBackground(PaintEventArgs e)
        {
        }
    }

    internal sealed class AccentButton : Control
    {
        private bool hovered;
        private bool pressed;

        public bool Primary { get; set; }
        public bool Danger { get; set; }

        public AccentButton()
        {
            SetStyle(ControlStyles.SupportsTransparentBackColor, true);
            SetStyle(ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer, true);
            BackColor = Color.Transparent;
            ForeColor = UiKit.Text;
            Font = UiKit.Segoe(10F, FontStyle.Bold);
            TabStop = true;
            AccessibleRole = AccessibleRole.PushButton;
            Cursor = Cursors.Hand;
            Size = new Size(128, 40);
        }

        protected override void OnMouseEnter(EventArgs e)
        {
            hovered = true;
            Invalidate();
            base.OnMouseEnter(e);
        }

        protected override void OnMouseLeave(EventArgs e)
        {
            hovered = false;
            pressed = false;
            Invalidate();
            base.OnMouseLeave(e);
        }

        protected override void OnMouseDown(MouseEventArgs mevent)
        {
            pressed = true;
            Invalidate();
            base.OnMouseDown(mevent);
        }

        protected override void OnMouseUp(MouseEventArgs mevent)
        {
            pressed = false;
            Invalidate();
            base.OnMouseUp(mevent);
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            UiKit.PaintParentBackground(this, e);
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            var rect = new Rectangle(0, 0, Width - 1, Height - 1);

            if (Primary || Danger)
            {
                var left = UiKit.AccentBlue;
                var right = UiKit.AccentBlue;
                if (!Enabled)
                {
                    left = Color.FromArgb(72, 72, 78);
                    right = Color.FromArgb(72, 72, 78);
                }
                else if (pressed)
                {
                    left = Color.FromArgb(108, 182, 213);
                    right = left;
                }
                else if (hovered)
                {
                    left = Color.FromArgb(157, 222, 249);
                    right = left;
                }

                using (var path = UiKit.RoundRect(rect, 12))
                using (var brush = new LinearGradientBrush(rect, left, right, 0F))
                {
                    e.Graphics.FillPath(brush, path);
                }
            }
            else
            {
                var fillColor = hovered ? Color.FromArgb(42, 42, 47) : UiKit.Surface2;
                if (pressed)
                {
                    fillColor = Color.FromArgb(27, 27, 31);
                }

                using (var path = UiKit.RoundRect(rect, 12))
                using (var fill = new SolidBrush(fillColor))
                {
                    e.Graphics.FillPath(fill, path);
                }
            }

            var textColor = Enabled
                ? (Primary || Danger ? Color.FromArgb(18, 18, 20) : UiKit.Text)
                : Color.FromArgb(120, 120, 128);

            TextRenderer.DrawText(
                e.Graphics,
                Text,
                Font,
                rect,
                textColor,
                TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter | TextFormatFlags.EndEllipsis);
            if (Focused)
            {
                var focusRect = Rectangle.Inflate(rect, -3, -3);
                using (var focus = UiKit.RoundRect(focusRect, 9))
                using (var pen = new Pen(Primary || Danger ? UiKit.Background : UiKit.AccentBlue, 1.5F))
                    e.Graphics.DrawPath(pen, focus);
            }
        }

        protected override void OnGotFocus(EventArgs e) { base.OnGotFocus(e); Invalidate(); }
        protected override void OnLostFocus(EventArgs e) { base.OnLostFocus(e); Invalidate(); }
        protected override void OnKeyDown(KeyEventArgs e)
        {
            base.OnKeyDown(e);
            if (Enabled && (e.KeyCode == Keys.Space || e.KeyCode == Keys.Enter))
            {
                OnClick(EventArgs.Empty);
                e.Handled = true;
                e.SuppressKeyPress = true;
            }
        }

        protected override void OnPaintBackground(PaintEventArgs pevent)
        {
        }
    }

    internal sealed class WindowButton : Control
    {
        private bool hovered;

        public WindowButton(string text)
        {
            SetStyle(ControlStyles.SupportsTransparentBackColor, true);
            SetStyle(ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer, true);
            Text = text;
            BackColor = Color.Transparent;
            ForeColor = UiKit.MutedText;
            Font = UiKit.Segoe(11F, FontStyle.Regular);
            Size = new Size(34, 32);
            Cursor = Cursors.Hand;
        }

        protected override void OnMouseEnter(EventArgs e)
        {
            hovered = true;
            Invalidate();
            base.OnMouseEnter(e);
        }

        protected override void OnMouseLeave(EventArgs e)
        {
            hovered = false;
            Invalidate();
            base.OnMouseLeave(e);
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            UiKit.PaintParentBackground(this, e);
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            var rect = new Rectangle(0, 0, Width - 1, Height - 1);
            if (hovered)
            {
                using (var path = UiKit.RoundRect(rect, 8))
                using (var fill = new SolidBrush(Color.FromArgb(35, 35, 39)))
                {
                    e.Graphics.FillPath(fill, path);
                }
            }

            using (var pen = new Pen(hovered ? Color.White : UiKit.MutedText, 1.6F))
            {
                pen.StartCap = LineCap.Round;
                pen.EndCap = LineCap.Round;
                if (Text == "-")
                {
                    e.Graphics.DrawLine(pen, 11, 17, 23, 17);
                }
                else
                {
                    e.Graphics.DrawLine(pen, 12, 11, 22, 21);
                    e.Graphics.DrawLine(pen, 22, 11, 12, 21);
                }
            }
        }

        protected override void OnPaintBackground(PaintEventArgs pevent)
        {
        }
    }
}
