cargo build -p klarsyn-service
if ($LASTEXITCODE -ne 0) { exit 1 }
Start-Process -Verb RunAs -FilePath "$PWD\target\debug\klarsyn-service.exe" -ArgumentList "console"
