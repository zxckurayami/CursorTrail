using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

namespace CursorTrailInstaller
{
    internal static class UpdateInstall
    {
        private const string AppExe = "Cursor Trail.exe";
        private const string Uninstaller = "CursorTrailUninstall.exe";
        private const string UninstallKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\CursorTrail";
        private static readonly string[] AppFiles = { "icon.ico", "README.md", "README.en.md", "PERFORMANCE.md" };

        public static int Run(string[] args, string version)
        {
            int pid;
            if (args.Length != 3 || !int.TryParse(args[1], out pid) || pid <= 0)
            {
                return 2;
            }

            var setupDir = Path.GetDirectoryName(Assembly.GetExecutingAssembly().Location);
            var ready = Path.Combine(setupDir, "update-ready");
            var cancelled = Path.Combine(setupDir, "update-cancelled");
            string stage = null;
            var files = new List<string>();
            bool signalled = false, preserveBackup = false;
            try
            {
                using (var old = Process.GetProcessById(pid))
                {
                    // Keep the actual process handle open, even if its PID is reused.
                    if (old.Handle == IntPtr.Zero) return 2;
                    var exe = Path.GetFullPath(old.MainModule.FileName);
                    var appDir = Path.GetDirectoryName(exe);
                    if (!SamePath(Path.GetFileName(exe), AppExe) || SamePath(setupDir, appDir)) return 2;
                    RejectReparsePoint(appDir);
                    RejectReparsePoint(exe);
                    var current = FileVersionInfo.GetVersionInfo(exe);
                    Version currentVersion;
                    if (current.ProductName != "Cursor Trail" ||
                        !Version.TryParse(current.ProductVersion, out currentVersion) ||
                        currentVersion >= new Version(version)) return 2;

                    bool acquired;
                    using (var updateLock = new Mutex(false, LockName(appDir), out acquired))
                    {
                        if (!acquired || File.Exists(cancelled)) return 2;
                        bool registered = IsRegisteredAt(appDir);
                        files.AddRange(AppFiles);
                        if (registered) files.Add(Uninstaller);
                        // Replace the executable last. Portable copies never acquire an uninstaller.
                        files.Add(AppExe);
                        stage = Path.Combine(appDir, ".cursortrail-update-" + Guid.NewGuid().ToString("N"));
                        Directory.CreateDirectory(stage);
                        StageFiles(appDir, stage, files);
                        if (File.Exists(cancelled)) return 2;

                        // The app waits for this receipt before asking its threads to shut down.
                        using (File.Open(ready, FileMode.CreateNew, FileAccess.Write, FileShare.Read)) { }
                        signalled = true;
                        var deadline = Stopwatch.StartNew();
                        while (!old.WaitForExit(200))
                        {
                            if (File.Exists(cancelled)) return 2;
                            if (deadline.ElapsedMilliseconds >= 20000)
                            {
                                ShowError(args[2], "timeout", null);
                                return 3;
                            }
                        }
                        if (File.Exists(cancelled)) return 2;

                        try
                        {
                            ApplyFiles(appDir, stage, files, registered, version, ref preserveBackup);
                        }
                        catch (Exception)
                        {
                            if (!preserveBackup) TryLaunch(exe);
                            throw;
                        }

                        if (!TryLaunch(exe))
                        {
                            ShowError(args[2], "restart", null);
                            return 5;
                        }
                        return 0;
                    }
                }
            }
            catch (Exception)
            {
                if (signalled) ShowError(args[2], "install", preserveBackup ? stage : null);
                return signalled ? 4 : 2;
            }
            finally
            {
                if (signalled) DeleteFile(ready);
                if (stage != null && !preserveBackup)
                {
                    foreach (var name in files)
                    {
                        DeleteFile(Path.Combine(stage, name));
                        DeleteFile(Path.Combine(stage, name + ".previous"));
                    }
                    try { Directory.Delete(stage, false); } catch (IOException) { } catch (UnauthorizedAccessException) { }
                }
            }
        }

        private static bool SamePath(string a, string b)
        {
            return string.Equals(a, b, StringComparison.OrdinalIgnoreCase);
        }

        private static string LockName(string directory)
        {
            using (var sha = SHA256.Create())
            {
                return @"Local\CursorTrail.Update." + Convert.ToBase64String(sha.ComputeHash(
                    Encoding.UTF8.GetBytes(directory.ToUpperInvariant()))).Replace('/', '_');
            }
        }

        private static bool IsRegisteredAt(string appDir)
        {
            using (var key = Registry.CurrentUser.OpenSubKey(UninstallKey))
            {
                var location = key == null ? null : key.GetValue("InstallLocation") as string;
                if (string.IsNullOrWhiteSpace(location)) return false;
                try { return SamePath(Path.GetFullPath(location).TrimEnd('\\', '/'), appDir.TrimEnd('\\', '/')); }
                catch (ArgumentException) { return false; }
                catch (NotSupportedException) { return false; }
            }
        }

        private static void RejectReparsePoint(string path)
        {
            try
            {
                if ((File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0)
                {
                    throw new IOException("Update target is a reparse point.");
                }
            }
            catch (FileNotFoundException) { }
        }

        private static void StageFiles(string appDir, string stage, List<string> files)
        {
            using (var stream = Assembly.GetExecutingAssembly().GetManifestResourceStream("CursorTrail.Payload.zip"))
            using (var archive = new ZipArchive(stream, ZipArchiveMode.Read))
            {
                long size = 0;
                foreach (var name in files)
                {
                    var entry = archive.Entries.Single(e => e.FullName == name);
                    size += entry.Length;
                    if (size > 32 * 1024 * 1024) throw new IOException("Update payload is too large.");
                    RejectReparsePoint(Path.Combine(appDir, name));
                    // The allowlist is also the destination name. Settings and unrelated user files are never written.
                    entry.ExtractToFile(Path.Combine(stage, name), false);
                }
            }
        }

        private static void ApplyFiles(string appDir, string stage, List<string> files, bool registered, string version, ref bool preserveBackup)
        {
            var applied = new List<string>();
            try
            {
                foreach (var name in files)
                {
                    var destination = Path.Combine(appDir, name);
                    var source = Path.Combine(stage, name);
                    RejectReparsePoint(destination);
                    if (File.Exists(destination))
                    {
                        File.Replace(source, destination, source + ".previous", true);
                    }
                    else
                    {
                        File.Move(source, destination);
                    }
                    applied.Add(name);
                }
                if (registered && IsRegisteredAt(appDir))
                {
                    using (var key = Registry.CurrentUser.OpenSubKey(UninstallKey, true))
                    {
                        if (key != null) key.SetValue("DisplayVersion", version);
                    }
                }
            }
            catch (Exception)
            {
                for (int index = applied.Count - 1; index >= 0; index--)
                {
                    var name = applied[index];
                    var destination = Path.Combine(appDir, name);
                    var backup = Path.Combine(stage, name + ".previous");
                    try
                    {
                        if (File.Exists(backup))
                        {
                            if (File.Exists(destination)) File.Replace(backup, destination, null, true);
                            else File.Move(backup, destination);
                        }
                        else File.Delete(destination);
                    }
                    catch (Exception)
                    {
                        preserveBackup = true;
                    }
                }
                throw;
            }
        }

        private static bool TryLaunch(string exe)
        {
            try
            {
                using (var launched = Process.Start(new ProcessStartInfo
                {
                    FileName = exe,
                    Arguments = "--settings",
                    WorkingDirectory = Path.GetDirectoryName(exe),
                    UseShellExecute = false
                })) { return launched != null; }
            }
            catch (Exception) { return false; }
        }

        private static void DeleteFile(string path)
        {
            try { File.Delete(path); } catch (IOException) { } catch (UnauthorizedAccessException) { }
        }

        private static void ShowError(string language, string kind, string backup)
        {
            string[] copy;
            switch (language)
            {
                case "ru": copy = new[] { "Обновление Cursor Trail", "Приложение не завершило работу. Закройте его и повторите обновление.", "Не удалось установить обновление.", "Обновление установлено. Откройте Cursor Trail вручную.", "Резервные файлы сохранены в папке", "Закрыть" }; break;
                case "zh": copy = new[] { "更新 Cursor Trail", "应用未退出。请关闭它并重试更新。", "无法安装更新。", "更新已安装。请手动打开 Cursor Trail。", "备份文件保存在", "关闭" }; break;
                case "ja": copy = new[] { "Cursor Trail の更新", "アプリが終了しませんでした。閉じてから更新をやり直してください。", "更新をインストールできませんでした。", "更新をインストールしました。Cursor Trail を手動で開いてください。", "バックアップの保存先", "閉じる" }; break;
                default: copy = new[] { "Cursor Trail update", "The app did not close. Close it and try updating again.", "The update could not be installed.", "The update was installed. Open Cursor Trail manually.", "Backup files are in", "Close" }; break;
            }
            var message = copy[kind == "timeout" ? 1 : kind == "restart" ? 3 : 2];
            if (backup != null) message += "\r\n\r\n" + copy[4] + "\r\n" + backup;
            using (var form = new UpdateErrorForm(copy[0], message, copy[5])) Application.Run(form);
        }

        private sealed class UpdateErrorForm : InstallerShellForm
        {
            internal UpdateErrorForm(string title, string message, string closeText)
            {
                Text = title;
                ClientSize = new Size(540, 260);
                BuildChrome(title);
                Controls.Add(UiKit.MakeLabel(message, 10.5F, FontStyle.Regular, UiKit.Text, new Point(28, 69), new Size(484, 115)));
                var close = new AccentButton { Text = closeText, Primary = true, Location = new Point(390, 198), Size = new Size(122, 38) };
                close.Click += delegate { Close(); };
                Controls.Add(close);
                ActiveControl = close;
            }

            protected override bool ProcessCmdKey(ref Message message, Keys keyData)
            {
                if (keyData == Keys.Escape)
                {
                    Close();
                    return true;
                }
                return base.ProcessCmdKey(ref message, keyData);
            }
        }
    }
}
