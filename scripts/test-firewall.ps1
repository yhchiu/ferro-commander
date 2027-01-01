# Shows that the program brings no question and no rule to the firewall of Windows, and that
# other users cannot see the addresses it gives to players. It changes the computer, so it is
# only for ones that are thrown away afterwards. Has to run as an administrator.
#
# Usage: test-firewall.ps1 -Before
#        cargo test --workspace
#        test-firewall.ps1
param([switch]$Before)
$ErrorActionPreference = 'Stop'

if ($Before) {
    # Servers are quiet about what they block otherwise.
    Set-NetFirewallProfile -All -Enabled True -NotifyOnListen True
    Get-NetFirewallProfile | Format-Table Name, Enabled, NotifyOnListen
    exit
}

$key = 'HKLM:\SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules'
function Rules([string]$program) {
    $rules = (Get-ItemProperty $key).PSObject.Properties.Value
    @($rules | Where-Object { $_ -is [string] -and $_ -like "*|App=*$program*" })
}

$folder = (Resolve-Path "$PSScriptRoot\..\target").Path
$found = Rules "$folder\"
if ($found) { throw "There are rules for programs of this project: $found" }
'There is no rule for programs of this project.'

# The same must not be true of a program that listens for other computers, or this shows nothing.
$listen = '$all = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Any, 0); ' +
    '$all.Start(); Start-Sleep 20'
$program = 'WindowsPowerShell\v1.0\powershell.exe'
$rulesBefore = (Rules $program).Count
$other = Start-Process powershell -PassThru -ArgumentList '-NoProfile', '-Command', $listen
Start-Sleep 15
$asks = Get-Process | Where-Object { $_.MainWindowTitle -match 'Firewall|Security' }
if ((Rules $program).Count -gt $rulesBefore -or $asks) {
    "A program that listens for others is noticed: $($asks.MainWindowTitle)"
} else {
    '::warning::This computer does not ask about any program, so the check above shows little.'
}
$other | Wait-Process -Timeout 60

# Players have the address in their command line. Another user needs a handle to read that.
# A task has a session of its own, like somebody else at this computer. A program that is
# started with the password of another user shares the session, and may see more.
$name = 'somebody'
$password = [guid]::NewGuid().ToString('N') + 'aA1!'
New-LocalUser $name -Password (ConvertTo-SecureString $password -AsPlainText -Force) | Out-Null
# This group may run tasks.
Add-LocalGroupMember -SID 'S-1-5-32-559' -Member $name
$answer = "$env:PUBLIC\answer.txt"
$script = "$env:PUBLIC\look.ps1"
Set-Content $script @"
`$ErrorActionPreference = 'Stop'
`$said = try {
    Add-Type -Namespace Test -Name Programs -MemberDefinition '[DllImport("kernel32", SetLastError = true)] public static extern System.IntPtr OpenProcess(uint access, bool inherit, int id);'
    `$own = [Test.Programs]::OpenProcess(0x1000, `$false, `$PID)
    `$other = [Test.Programs]::OpenProcess(0x1000, `$false, $PID)
    `$code = [System.Runtime.InteropServices.Marshal]::GetLastWin32Error()
    `$line = (Get-CimInstance Win32_Process -Filter "ProcessId = $PID").CommandLine
    "own=`$(`$own -ne [IntPtr]::Zero) other=`$(`$other -ne [IntPtr]::Zero) code=`$code line=`$([bool]`$line)"
} catch { "could not look: `$_" }
Set-Content '$answer.new' `$said
Move-Item '$answer.new' '$answer'
"@
$action = New-ScheduledTaskAction -Execute 'powershell.exe' `
    -Argument "-NoProfile -ExecutionPolicy Bypass -File $script"
Register-ScheduledTask 'look' -Action $action -User "$env:COMPUTERNAME\$name" -Password $password |
    Start-ScheduledTask
foreach ($second in 1..120) {
    if (Test-Path $answer) { break }
    Start-Sleep 1
}
if (-not (Test-Path $answer)) {
    Get-ScheduledTaskInfo 'look' | Format-List LastRunTime, LastTaskResult
    throw 'Another user said nothing.'
}
$said = Get-Content $answer
"Another user: $said"
if ($said -notlike 'own=True other=False*line=False') {
    throw 'Another user could not look, or can see the command line of a program of this user.'
}
