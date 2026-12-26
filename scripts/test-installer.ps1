# Installs, starts, updates and removes the program on a real Windows, without questions.
# It changes the computer, so it is only for ones that are thrown away afterwards. Has to run
# as an administrator. `test-installer.sh` tests the windows of the installer in Wine.
#
# Usage: test-installer.ps1 FOLDER [FOLDER FOR PICTURES]
#
# The first folder has the installers for x86_64 and i686.
param([string]$Installers, [string]$Pictures = $Installers)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
# Saves passwords as the program does, see secrets.rs.
Add-Type -Namespace Test -Name Passwords -MemberDefinition @'
[StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
struct Credential {
    public uint Flags, Type;
    public string TargetName, Comment;
    public long LastWritten;
    public uint Size;
    public IntPtr Blob;
    public uint Persist, AttributeCount;
    public IntPtr Attributes;
    public string TargetAlias, UserName;
}
[DllImport("advapi32", CharSet = CharSet.Unicode, SetLastError = true)]
static extern bool CredWriteW(ref Credential credential, uint flags);
[DllImport("advapi32", CharSet = CharSet.Unicode, SetLastError = true)]
static extern bool CredDeleteW(string target, uint type, uint flags);
[DllImport("advapi32", CharSet = CharSet.Unicode, SetLastError = true)]
static extern bool CredEnumerateW(string filter, uint flags, out int count, out IntPtr list);
[DllImport("advapi32")]
static extern void CredFree(IntPtr list);

static void Check(bool success) {
    if (!success) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
}
public static void Save(string target) {
    var credential = new Credential { Type = 1, TargetName = target, UserName = "me", Persist = 2 };
    credential.Size = 6;
    credential.Blob = Marshal.StringToCoTaskMemUTF8("secret");
    Check(CredWriteW(ref credential, 0));
    Marshal.FreeCoTaskMem(credential.Blob);
}
public static void Delete(string target) {
    Check(CredDeleteW(target, 1, 0));
}
public static string[] List() {
    int count;
    IntPtr list;
    Check(CredEnumerateW(null, 0, out count, out list));
    var targets = new string[count];
    for (int i = 0; i < count; i++) {
        var credential = Marshal.ReadIntPtr(list, i * IntPtr.Size);
        targets[i] = Marshal.PtrToStructure<Credential>(credential).TargetName;
    }
    CredFree(list);
    return targets;
}
'@

$x64 = (Get-Item "$Installers\*-x86_64-setup.exe").FullName
$x86 = (Get-Item "$Installers\*-i686-setup.exe").FullName
$version = [regex]::Match($x64, 'ferro-commander-([^-]+)-').Groups[1].Value
$name = 'Ferro Commander'
$menu = 'Microsoft\Windows\Start Menu\Programs\Ferro Commander.lnk'
$settings = "$env:APPDATA\$name"
$kinds = @{
    x86_64 = @{ Setup = $x64; Folder = "$env:ProgramFiles\$name"; View = 'Registry64' }
    i686 = @{ Setup = $x86; Folder = "${env:ProgramFiles(x86)}\$name"; View = 'Registry32' }
}

function Assert($Condition, $Message) {
    if (-not $Condition) { throw $Message }
}
function Run($Program, $Arguments) {
    (Start-Process $Program $Arguments -Wait -PassThru).ExitCode
}
# The uninstaller goes on as a copy of itself, unless it is told where it is.
function Remove($Folder, $Arguments = '/S') {
    $code = Run "$Folder\uninstall.exe" "$Arguments _?=$Folder"
    if ($code -eq 0) {
        $left = (Get-ChildItem $Folder).Name -join ', '
        Assert ($left -eq 'uninstall.exe') "Files are left in ${Folder}: $left"
        Remove-Item -Recurse $Folder
    }
    $code
}
function Entry($Hive, $View) {
    $path = "Software\Microsoft\Windows\CurrentVersion\Uninstall\$name"
    [Microsoft.Win32.RegistryKey]::OpenBaseKey($Hive, $View).OpenSubKey($path)
}
function Test-Program($Folder, $Entry, $Shortcut) {
    Assert ($Entry.GetValue('DisplayVersion') -eq $version) 'Windows shows another version'
    Assert ($Entry.GetValue('InstallLocation') -eq $Folder) 'Windows shows another folder'
    $target = (New-Object -ComObject WScript.Shell).CreateShortcut($Shortcut).TargetPath
    Assert ($target -eq "$Folder\ferrocmd.exe") "The start menu leads to $target"
    $plugins = & "$Folder\ferrocmd.exe" --plugins | Out-String
    Assert ($LASTEXITCODE -eq 0) $plugins
    $lines = $plugins.Trim() -split '\r?\n'
    Assert ($lines.Count -eq (Get-ChildItem "$Folder\plugins").Count) $plugins
}
function Assert-Nothing($When) {
    foreach ($place in $kinds.x86_64.Folder, $kinds.i686.Folder, "$env:LOCALAPPDATA\Programs\$name",
        "$env:ProgramData\$menu", "$env:APPDATA\$menu") {
        Assert (-not (Test-Path $place)) "$place is still there $When"
    }
    foreach ($view in 'Registry64', 'Registry32') {
        Assert (-not (Entry LocalMachine $view)) "Windows still knows it $When"
        Assert (-not (Entry CurrentUser $view)) "Windows still knows it $When"
    }
}
function Save-Picture($Name) {
    $size = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Size
    $picture = New-Object System.Drawing.Bitmap $size.Width, $size.Height
    [System.Drawing.Graphics]::FromImage($picture).CopyFromScreen(0, 0, 0, 0, $size)
    $picture.Save("$Pictures\$Name.png")
}

Assert-Nothing 'before the test'
foreach ($arch in $kinds.Keys) {
    $kind = $kinds[$arch]
    Write-Output "$arch for everybody"
    Assert ((Run $kind.Setup '/S /AllUsers') -eq 0) 'It was not installed'
    Test-Program $kind.Folder (Entry LocalMachine $kind.View) "$env:ProgramData\$menu"

    Write-Output "$arch while it runs"
    # Runners have no OpenGL that is good enough, so this also tests that it does without.
    $program = Start-Process "$($kind.Folder)\ferrocmd.exe" 'C:\Windows', 'C:\' -PassThru
    foreach ($try in 1..60) {
        Start-Sleep -Milliseconds 500
        $running = Get-Process ferrocmd -ErrorAction SilentlyContinue |
            Where-Object MainWindowTitle -EQ $name | Select-Object -First 1
        if ($running) { break }
    }
    Assert $running 'There is no window'
    Start-Sleep 3
    Save-Picture "windows-$arch"
    Assert ((Run $kind.Setup '/S /AllUsers') -ne 0) 'It was replaced while it was running'
    Assert ((Remove $kind.Folder) -ne 0) 'It was removed while it was running'
    Assert $running.CloseMainWindow() 'The window cannot be closed'
    Assert $running.WaitForExit(20000) 'It did not end'
    Wait-Process ferrocmd -Timeout 20 -ErrorAction SilentlyContinue
    Test-Program $kind.Folder (Entry LocalMachine $kind.View) "$env:ProgramData\$menu"
    Assert (Test-Path "$settings\settings.json") 'It has not saved its settings'

    Write-Output "$arch is removed"
    Assert ((Remove $kind.Folder) -eq 0) 'It was not removed'
    Assert-Nothing "after $arch was removed"
    Assert (Test-Path "$settings\settings.json") 'The settings are gone'

    Write-Output "$arch only for the user, and then with the settings"
    Assert ((Run $kind.Setup '/S /CurrentUser') -eq 0) 'It was not installed'
    $folder = "$env:LOCALAPPDATA\Programs\$name"
    Test-Program $folder (Entry CurrentUser $kind.View) "$env:APPDATA\$menu"
    $others = "$name for others/7", 'Another program/7'
    foreach ($target in @("$name/7", "$name/7/1") + $others) { [Test.Passwords]::Save($target) }
    $before = [Test.Passwords]::List()
    Assert ($before -contains "$name/7/1") "The passwords were not saved: $($before -join ', ')"
    Assert ((Remove $folder '/S /Settings') -eq 0) 'It was not removed'
    Assert-Nothing "after $arch was removed for the user"
    Assert (-not (Test-Path $settings)) 'The settings are still there'
    $after = [Test.Passwords]::List()
    $expected = $before | Where-Object { $_ -notlike "$name/*" }
    Assert (($after -join ', ') -eq ($expected -join ', ')) "These passwords are left: $($after -join ', ')"
    foreach ($target in $others) { [Test.Passwords]::Delete($target) }
}

Write-Output 'One kind takes the place of the other'
Assert ((Run $x86 '/S /AllUsers') -eq 0) 'It was not installed'
Assert ((Run $x64 '/S /AllUsers') -eq 0) 'It was not installed'
Assert (-not (Test-Path $kinds.i686.Folder)) 'The version for 32 bits is still there'
Test-Program $kinds.x86_64.Folder (Entry LocalMachine Registry64) "$env:ProgramData\$menu"
Assert ((Run $x86 '/S /AllUsers') -eq 0) 'It was not installed'
Assert (-not (Test-Path $kinds.x86_64.Folder)) 'The version for 64 bits is still there'
# As Windows removes it: the uninstaller ends at once, and its copy does the work.
$command = (Entry LocalMachine Registry32).GetValue('QuietUninstallString')
cmd /c $command
foreach ($try in 1..60) {
    if (-not (Test-Path $kinds.i686.Folder)) { break }
    Start-Sleep -Milliseconds 500
}
Assert-Nothing 'at the end'
Write-Output 'The installers work.'
