# Builds fmlibre-mcp.exe on Windows and prints an MCP config snippet (the JSON shape Claude Desktop, Gemini CLI and others use).
# Needs: Rust (https://rustup.rs) and Visual Studio Build Tools with "Desktop development with C++".
# Usage: powershell -ExecutionPolicy Bypass -File build-windows.ps1 [-AllowWrites]
param([switch]$AllowWrites)

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "cargo was not found. Install Rust (https://rustup.rs), then open a new PowerShell."
}

Write-Host "Building (the first build takes a few minutes) ..."
Write-Host "If it fails with 'Access is denied', quit your MCP client (it keeps the old .exe open) and run this again."
Push-Location $here
try { cargo build --release } finally { Pop-Location }

$exe = Join-Path $here "target\release\fmlibre-mcp.exe"
if (-not (Test-Path $exe)) { throw "Build failed: $exe not found." }

$server = @{ command = $exe }
if ($AllowWrites) { $server.args = @("--allow-writes") }
$json = @{ mcpServers = @{ 'fmlibre-mcp' = $server } } | ConvertTo-Json -Depth 5
Write-Host ""
Write-Host "Built: $exe" -ForegroundColor Green
Write-Host "Add this to your AI app's MCP config (see the README for Claude, ChatGPT/Codex, Gemini CLI and others):"
Write-Host $json
if (-not $AllowWrites) { Write-Host "Read-only. Run again with -AllowWrites for a config that lets the AI edit." }
