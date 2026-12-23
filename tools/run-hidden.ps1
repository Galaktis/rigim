# Runs a command line on a separate, never-shown Windows desktop, so the windows it opens are
# invisible (Rigim has no headless mode: --bench, --screenshot and --record all open a window).
# Rendering, benches and screenshots work there. Use --mute or --bench so nothing plays either.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\run-hidden.ps1 `
#     -CommandLine "target\release\rigim.exe --file song.mp3 --bench --seconds 40 --viz apsu" `
#     -Output bench-apsu.txt
#
# The program's stdout and stderr go to -Output; this script prints "exit code: N" (9999: killed
# after -TimeoutSeconds). Relative paths in -CommandLine are relative to -WorkDir (default: the
# repository root); give -Output as an absolute path, or relative to -WorkDir.
param(
    [Parameter(Mandatory = $true)][string]$CommandLine,
    [Parameter(Mandatory = $true)][string]$Output,
    [string]$WorkDir = "",
    [int]$TimeoutSeconds = 120
)
# (Windows PowerShell 5.1 has no $PSScriptRoot yet while binding parameter defaults.)
if (-not $WorkDir) { $WorkDir = Split-Path -Parent $PSScriptRoot }

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class HiddenDesktop {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct STARTUPINFO {
        public int cb; public string lpReserved; public string lpDesktop; public string lpTitle;
        public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
        public short wShowWindow, cbReserved2; public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
    }
    [StructLayout(LayoutKind.Sequential)]
    public struct PROCESS_INFORMATION { public IntPtr hProcess, hThread; public int dwProcessId, dwThreadId; }

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern IntPtr CreateDesktop(string name, IntPtr device, IntPtr devmode, int flags, uint access, IntPtr sa);
    [DllImport("user32.dll", SetLastError = true)]
    public static extern bool CloseDesktop(IntPtr h);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern bool CreateProcess(string app, System.Text.StringBuilder cmd, IntPtr pa, IntPtr ta, bool inherit,
        uint flags, IntPtr env, string cwd, ref STARTUPINFO si, out PROCESS_INFORMATION pi);
    [DllImport("kernel32.dll")] public static extern uint WaitForSingleObject(IntPtr h, uint ms);
    [DllImport("kernel32.dll")] public static extern bool GetExitCodeProcess(IntPtr h, out uint code);
    [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h);

    public static int Run(string commandLine, string cwd, int timeoutMs) {
        const uint GENERIC_ALL = 0x10000000;
        // A desktop of its own in the same window station: never the input desktop, so never shown.
        IntPtr desktop = CreateDesktop("RigimHidden", IntPtr.Zero, IntPtr.Zero, 0, GENERIC_ALL, IntPtr.Zero);
        if (desktop == IntPtr.Zero) return -1000 - Marshal.GetLastWin32Error();
        var si = new STARTUPINFO();
        si.cb = Marshal.SizeOf(typeof(STARTUPINFO));
        si.lpDesktop = "RigimHidden";
        PROCESS_INFORMATION pi;
        const uint CREATE_NO_WINDOW = 0x08000000;
        if (!CreateProcess(null, new System.Text.StringBuilder(commandLine), IntPtr.Zero, IntPtr.Zero, false,
                CREATE_NO_WINDOW, IntPtr.Zero, cwd, ref si, out pi)) {
            int e = Marshal.GetLastWin32Error(); CloseDesktop(desktop); return -2000 - e;
        }
        uint code = 0;
        if (WaitForSingleObject(pi.hProcess, (uint)timeoutMs) != 0) {
            // Timed out: kill the whole tree (cmd and the program it started).
            System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("taskkill", "/T /F /PID " + pi.dwProcessId) {
                CreateNoWindow = true, UseShellExecute = false }).WaitForExit();
            code = 9999;
        } else {
            GetExitCodeProcess(pi.hProcess, out code);
        }
        CloseHandle(pi.hThread); CloseHandle(pi.hProcess); CloseDesktop(desktop);
        return (int)code;
    }
}
'@

$full = "cmd.exe /d /c `"$CommandLine > `"$Output`" 2>&1`""
$code = [HiddenDesktop]::Run($full, $WorkDir, $TimeoutSeconds * 1000)
Write-Output "exit code: $code"
