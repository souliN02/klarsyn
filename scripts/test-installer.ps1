# Installs Klarsyn with the real installer, checks that the search service does what section 8 of
# INSTRUCTIONS.md says, and removes everything again. Build the installer first: npm run release
if (-not $env:GITHUB_ACTIONS) { throw "This installs and deletes things as administrator, so it only runs on GitHub's machine" }
$ErrorActionPreference = "Stop"
$folder = "$env:ProgramFiles\Klarsyn"
$data = "$env:ProgramData\Klarsyn"
$service = "$folder\klarsyn-service.exe"
$installer = (Get-ChildItem target\release\bundle\nsis\*-setup.exe).FullName

function Check([string]$what, $isTrue) {
  if (-not $isTrue) {
    Get-ChildItem "$data\*.log" -ErrorAction SilentlyContinue | Get-Content
    throw "NOT TRUE: $what"
  }
  "ok  $what"
}
function Install { (Start-Process $installer -ArgumentList "/S" -Wait -PassThru).ExitCode }
function Get-Search { Get-CimInstance Win32_Service -Filter "Name='KlarsynSearch'" }
# The window's own code asks the service, with the check that it is the real one
function Search-Files {
  # To the screen, or everything it prints would be part of the answer and always count as a yes
  cargo test -q -p klarsyn -- --ignored --nocapture the_installed_service | Out-Host
  $LASTEXITCODE -eq 0
}

Check "the installer works" ((Install) -eq 0)
$found = Get-Search
Check "the service runs as Windows itself" ($found.State -eq "Running" -and $found.StartName -eq "LocalSystem")
Check "it starts together with Windows" ($found.StartMode -eq "Auto")
Check "its path is in quotes, so no other program can get in between" ($found.PathName -eq "`"$service`" run")
Check "a new file is found, and a deleted one is not" (Search-Files)

& $service stop
Start-Sleep -Seconds 8 # longer than Windows waits before it starts a crashed service again
Check "it can be stopped, and stays stopped" ((Get-Search).State -eq "Stopped")
Check "the index was saved" (Test-Path "$data\names-C.bin")
$who = (Get-Acl $data).Access.IdentityReference.Value | Sort-Object
Check "only Windows and administrators can open the saved index" (($who -join ", ") -eq "BUILTIN\Administrators, NT AUTHORITY\SYSTEM")
& $service start
Check "it can be started" ((Get-Search).State -eq "Running")

$before = (Get-Search).ProcessId
Stop-Process -Id $before -Force
# Windows calls the dead one "running" for a moment, so this waits for another process
function Test-Restarted { $now = Get-Search; $now.State -eq "Running" -and $now.ProcessId -notin 0, $before }
for ($i = 0; $i -lt 60 -and -not (Test-Restarted); $i++) { Start-Sleep -Milliseconds 500 }
Check "Windows starts it again after a crash" (Test-Restarted)

Check "installing over it works" ((Install) -eq 0)
Check "it runs after that, and finds files" ((Get-Search).State -eq "Running" -and (Search-Files))

$copy = New-Item -ItemType Directory -Force "$env:TEMP\klarsyn-sandbox\elsewhere"
Copy-Item $service $copy
& "$copy\klarsyn-service.exe" install
Check "it can't be installed from a folder that other programs can write to" ($LASTEXITCODE -eq 1)
Check "and the installed one is still the one in Program Files" ((Get-Search).PathName -eq "`"$service`" run")

# The uninstaller goes on in the background, from a copy of itself
Start-Process "$folder\uninstall.exe" -ArgumentList "/S" -Wait
for ($i = 0; $i -lt 60 -and (Test-Path $folder); $i++) { Start-Sleep -Milliseconds 500 }
Check "the program is gone" (-not (Test-Path $folder))
Check "the service is gone" ($null -eq (Get-Search))
Check "the saved index and the log are gone" (-not (Test-Path $data))
exit 0 # and not the code of the installation that was refused on purpose
