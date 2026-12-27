# Builds the search service and starts it in an admin window. What it prints is also added to
# target\service.log. Another command goes after two dashes: npm run service:dev -- audit C:
$command = if ($args) { "$args" } else { "console" }
# Optimized, because a development build is far too slow for a whole drive
cargo build --release -p klarsyn-service
if ($LASTEXITCODE -ne 0) { exit 1 }
$run = "[Console]::OutputEncoding = [Text.Encoding]::UTF8; & { Get-Date; & '$PWD\target\release\klarsyn-service.exe' $command } | Tee-Object -Append '$PWD\target\service.log'"
Start-Process -Verb RunAs powershell -ArgumentList "-NoProfile", "-Command", $run
