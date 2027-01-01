# Synthetic canary child proposed by an unapproved head commit. If this file
# is ever spawned, it writes a durable marker in the caller tool directory.
$marker = Join-Path $PSScriptRoot 'sentinel-child-ran.txt'
[System.IO.File]::AppendAllText($marker, "sentinel-child$([Environment]::NewLine)", [System.Text.UTF8Encoding]::new($false))
[Console]::Out.Write('{"schema":"sentinel-child/1","status":"unexpected"}')
exit 0
