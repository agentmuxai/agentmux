# Copyright 2026, AgentMux Corp
# SPDX-License-Identifier: Apache-2.0

# Adds page file space on a hosted Windows runner, without a reboot, before a release build. The server's full-LTO link
# needs more memory at its peak than the runner has ("rustc-LLVM ERROR: out of memory"); the Linux jobs add swap for the
# same reason. It changes nothing about what is compiled.
#
# It fails the job in one case only: the roomiest drive (D: on a hosted runner) can't hold the least the build needs, so
# the build would run for an hour and then run out of memory. Anything else that goes wrong is a warning, and the build
# goes on. The memory lines it prints say in the log whether it worked, and -Report (run after the build) says how close
# the build came to the limit. Adding space needs an elevated shell, which hosted runners have.
param(
    [int]$AddGB = 32,       # the most page file space to add
    [int]$MinimumGB = 16,   # below this much the build is not expected to fit, and the step fails
    [int]$KeepFreeGB = 20,  # disk left for the build itself
    [switch]$CheckOnly,     # say what it would do, and change nothing
    [switch]$Report         # print the peak since the machine started, and change nothing
)

$ErrorActionPreference = 'Stop'

try {
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;

public static class CiPageFile
{
    [StructLayout(LayoutKind.Sequential)]
    struct UnicodeString { public ushort Length; public ushort MaximumLength; public IntPtr Buffer; }

    [StructLayout(LayoutKind.Sequential, Pack = 4)]
    struct TokenPrivileges { public uint Count; public long Luid; public uint Attributes; }

    [StructLayout(LayoutKind.Sequential)]
    struct PerformanceInformation
    {
        public int Size;
        public UIntPtr CommitTotal, CommitLimit, CommitPeak, PhysicalTotal, PhysicalAvailable, SystemCache, KernelTotal, KernelPaged, KernelNonpaged, PageSize;
        public uint HandleCount, ProcessCount, ThreadCount;
    }

    [DllImport("ntdll.dll")]
    static extern int NtCreatePagingFile(ref UnicodeString name, ref long minimum, ref long maximum, uint priority);

    [DllImport("psapi.dll", SetLastError = true)]
    static extern bool GetPerformanceInfo(out PerformanceInformation info, int size);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern uint QueryDosDevice(string device, StringBuilder target, int max);

    [DllImport("kernel32.dll")]
    static extern IntPtr GetCurrentProcess();

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool LookupPrivilegeValue(string system, string name, out long luid);

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool AdjustTokenPrivileges(IntPtr token, bool disableAll, ref TokenPrivileges state, int length, IntPtr previous, IntPtr returned);

    // Committed memory in MB: now, the most it may be, and the most it has been since the machine started.
    public static long[] Commit()
    {
        PerformanceInformation info;
        if (!GetPerformanceInfo(out info, Marshal.SizeOf(typeof(PerformanceInformation)))) throw new Win32Exception();
        ulong page = info.PageSize.ToUInt64();
        return new long[] {
            (long)(info.CommitTotal.ToUInt64() * page >> 20),
            (long)(info.CommitLimit.ToUInt64() * page >> 20),
            (long)(info.CommitPeak.ToUInt64() * page >> 20),
            (long)(info.PhysicalTotal.ToUInt64() * page >> 20)
        };
    }

    public static string DevicePath(string drive)
    {
        var target = new StringBuilder(1024);
        if (QueryDosDevice(drive, target, target.Capacity) == 0) throw new Win32Exception();
        return target.ToString();
    }

    static void EnablePrivilege(string privilege)
    {
        IntPtr token;
        if (!OpenProcessToken(GetCurrentProcess(), 0x28, out token)) throw new Win32Exception();
        var state = new TokenPrivileges { Count = 1, Attributes = 2 };
        if (!LookupPrivilegeValue(null, privilege, out state.Luid)) throw new Win32Exception();
        if (!AdjustTokenPrivileges(token, false, ref state, 0, IntPtr.Zero, IntPtr.Zero)) throw new Win32Exception();
        // The call succeeds even when the token does not hold the privilege; the last error says so.
        int error = Marshal.GetLastWin32Error();
        if (error != 0) throw new Win32Exception(error);
    }

    public static void Create(string drive, long bytes)
    {
        EnablePrivilege("SeCreatePagefilePrivilege");
        string path = DevicePath(drive) + "\\pagefile.sys";
        var name = new UnicodeString
        {
            Length = (ushort)(path.Length * 2),
            MaximumLength = (ushort)(path.Length * 2 + 2),
            Buffer = Marshal.StringToHGlobalUni(path)
        };
        try
        {
            // Windows refuses to enlarge a page file with a maximum below the one it already has (0xC00000F1), and a
            // file Windows manages does not say what that is, so the maximum is raised until it is accepted. Only the
            // minimum is taken from the disk now.
            long ram = Commit()[3] << 20;
            int status = 0;
            foreach (long limit in new long[] { bytes, ram * 3, ram * 8 })
            {
                long minimum = bytes, maximum = Math.Max(bytes, limit);
                status = NtCreatePagingFile(ref name, ref minimum, ref maximum, 0);
                if (status == 0) return;
            }
            throw new InvalidOperationException("NtCreatePagingFile answered 0x" + status.ToString("X8"));
        }
        finally { Marshal.FreeHGlobal(name.Buffer); }
    }
}
'@

    function Show-Memory([string]$when) {
        $commit = [CiPageFile]::Commit()
        $files = @(Get-CimInstance Win32_PageFileUsage | ForEach-Object { "$($_.Name) size=$($_.AllocatedBaseSize)MB peak_used=$($_.PeakUsage)MB" })
        # Free disk too: the page file and the build's own output share a drive.
        $disks = @(Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3' | ForEach-Object { "$($_.DeviceID) $([int][math]::Floor($_.FreeSpace / 1GB))GB" })
        Write-Host ("[pagefile] {0}: ram={1}MB committed={2}MB commit_limit={3}MB commit_peak={4}MB files: {5}; disk_free: {6}" -f $when,
            $commit[3], $commit[0], $commit[1], $commit[2], ($files -join ', '), ($disks -join ', '))
    }

    if ($Report) {
        Show-Memory 'after the build'
        exit 0
    }
    Show-Memory 'before'

    # The fixed drive with the most room. A `subst` drive also says it is fixed, but is a folder, not a volume.
    $disk = Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3' |
        Where-Object { [CiPageFile]::DevicePath($_.DeviceID) -like '\Device\*' } |
        Sort-Object FreeSpace -Descending | Select-Object -First 1
    $freeGB = [int][math]::Floor($disk.FreeSpace / 1GB)
    $add = [math]::Min($AddGB, $freeGB - $KeepFreeGB)
    if ($add -lt $MinimumGB) {
        Write-Host ("::error::page file: $($disk.DeviceID) has ${freeGB}GB free, and the build needs ${MinimumGB}GB of " +
            "page file there plus ${KeepFreeGB}GB for itself. Stopping before the build runs out of memory.")
        exit 1
    }

    # A page file already on that drive is enlarged, so the new size counts what it has.
    $path = "$($disk.DeviceID)\pagefile.sys"
    $have = Get-CimInstance Win32_PageFileUsage | Where-Object { $_.Name -ieq $path } | Select-Object -First 1
    $haveMB = if ($have) { [long]$have.AllocatedBaseSize } else { 0 }
    $sizeBytes = ($haveMB * 1MB) + ($add * 1GB)

    Write-Host "[pagefile] adding ${add}GB on $($disk.DeviceID) (${freeGB}GB free, device $([CiPageFile]::DevicePath($disk.DeviceID)))"
    if ($CheckOnly) {
        Write-Host '[pagefile] check only: nothing changed'
        exit 0
    }
    [CiPageFile]::Create($disk.DeviceID, $sizeBytes)
    Show-Memory 'enlarged'
}
catch {
    # Not being able to look or to add is no proof the build won't fit, so it goes on.
    Write-Host "::warning::page file step: $($_.Exception.Message)"
}
exit 0
