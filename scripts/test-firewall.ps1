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
$name = 'somebody'
$password = [guid]::NewGuid().ToString('N') + 'aA1!'
$secret = ConvertTo-SecureString $password -AsPlainText -Force
New-LocalUser $name -Password $secret | Out-Null
$answer = "$env:PUBLIC\answer.txt"
$script = "$env:PUBLIC\look.ps1"
Set-Content $script @"
Add-Type -Namespace Test -Name Programs -MemberDefinition '[DllImport("kernel32", SetLastError = true)] public static extern System.IntPtr OpenProcess(uint access, bool inherit, int id);'
`$own = [Test.Programs]::OpenProcess(0x1000, `$false, `$PID)
`$other = [Test.Programs]::OpenProcess(0x1000, `$false, $PID)
`$error = [System.Runtime.InteropServices.Marshal]::GetLastWin32Error()
`$line = (Get-CimInstance Win32_Process -Filter "ProcessId = $PID").CommandLine
"own=`$(`$own -ne 0) other=`$(`$other -ne 0) error=`$error line=`$([bool]`$line)" | Set-Content '$answer'
"@
$user = [pscredential]::new("$env:COMPUTERNAME\$name", $secret)
$look = Start-Process powershell -Credential $user -PassThru -WorkingDirectory $env:PUBLIC `
    -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $script
$look | Wait-Process -Timeout 120
$said = Get-Content $answer
"Another user: $said"
if ($said -notlike 'own=True other=False*line=False') {
    throw 'Another user can see the command line of a program of this user.'
}
