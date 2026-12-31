# Scute's PowerShell integration (Apache-2.0, written from the OSC 133 semantic prompt spec), for Windows PowerShell 5.1 and
# PowerShell 7. Scute starts the shell with a command that runs this file's text, after the person's own profile, so no
# execution policy is in the way. It loads Scute's shell setup if it is on, then marks each prompt (133 A/B), each command's
# output (C, with the command line) and its status (D), reports the working folder (OSC 7) and names the window (OSC 2).

if ($global:Scute) { return }
$global:Scute = @{ Esc = [char]27; Bel = [char]7; Ran = $false; Own = '' }

# Scute's folder, as the app finds it: `scee` in bin, the shell setup in kit (on while kit/on exists), the chosen prompt and
# the theme's colours in shell.
$Scute.Root = if ($env:XDG_DATA_HOME) { Join-Path $env:XDG_DATA_HOME 'scute' }
  elseif ($env:LOCALAPPDATA) { Join-Path $env:LOCALAPPDATA 'scute' }
  else { Join-Path $HOME '.local/share/scute' }
$Scute.Kit = Join-Path $Scute.Root 'kit'
$Scute.On = Test-Path (Join-Path $Scute.Kit 'on')
$Scute.Prompt = if ($env:SCUTE_PROMPT) { $env:SCUTE_PROMPT }
  else { "$(Get-Content -Raw -ErrorAction Ignore (Join-Path $Scute.Root 'shell/prompt'))".Trim() }

foreach ($dir in @((Join-Path $Scute.Kit 'bin'), (Join-Path $Scute.Root 'bin'))) {
  if (-not (Test-Path $dir) -or ($dir -like "$($Scute.Kit)*" -and -not $Scute.On)) { continue }
  $sep = [IO.Path]::PathSeparator
  $env:PATH = (@($dir) + ($env:PATH -split $sep | Where-Object { $_ -and $_ -ne $dir })) -join $sep
}

if ($Scute.On -and $Scute.Prompt -ne 'own') {
  # Only what the kit wrote: where the person has their own Starship config, the kit wrote none.
  $toml = Join-Path $Scute.Kit 'starship.toml'
  if (-not $env:STARSHIP_CONFIG -and (Test-Path $toml)) { $env:STARSHIP_CONFIG = $toml }
  if (Get-Command starship -ErrorAction Ignore) { Invoke-Expression (& starship init powershell | Out-String) }
}

# A Starship from the person's own profile, with no config of their own, draws agnoster too.
if ($Scute.Prompt -notin 'plain', 'own' -and $env:STARSHIP_SHELL -and -not $env:STARSHIP_CONFIG -and -not (Test-Path (Join-Path $HOME '.config/starship.toml'))) {
  $env:STARSHIP_CONFIG = Join-Path $Scute.Root 'shell/starship/agnoster.toml'
}

# Agnoster, as data/shell/starship/agnoster.toml draws it, in ANSI colours; only ever in place of PowerShell's own prompt.
# The branch is read from its file, without running git before every prompt.
function global:__scute_agnoster([bool]$failed) {
  $e = $Scute.Esc
  $blocks = "$(Get-Content -Raw -ErrorAction Ignore (Join-Path $Scute.Root 'shell/colours'))".Trim() -split ' '
  $a, $b = if ($blocks.Count -ge 2) { $blocks[0, 1] } else { 4, 2 }
  $here = $ExecutionContext.SessionState.Path.CurrentLocation
  $branch = ''
  if ($here.Provider.Name -eq 'FileSystem') {
    for ($d = $here.ProviderPath; $d; $d = Split-Path $d) {
      $head = Get-Content -LiteralPath (Join-Path $d '.git/HEAD') -TotalCount 1 -ErrorAction Ignore
      if ($head) { $branch = if ($head -match '^ref: refs/heads/(.*)') { $Matches[1] } else { "$head".Substring(0, 7) }; break }
    }
  }
  $folder = "$here"
  if ($folder -eq $HOME -or $folder.StartsWith($HOME + [IO.Path]::DirectorySeparatorChar)) { $folder = '~' + $folder.Substring($HOME.Length) }
  $bad = if ($failed) { "$e[31m$([char]0x2718)$e[39m " } else { '' }
  $tip = [char]0xE0B0
  $git = if ($branch) { "$e[3$a;4${b}m$tip$e[30m $([char]0xE0A0) $branch $e[49;3${b}m$tip" } else { "$e[49;3${a}m$tip" }
  "$e[0;40m $bad$([Environment]::UserName)@$([Environment]::MachineName.ToLower()) $e[30;4${a}m $folder $git$e[0m "
}

$own = "$function:prompt"
if ($Scute.Prompt -notin 'plain', 'own' -and $own -match '^\s*"PS \$\(\$executionContext\.SessionState\.Path\.CurrentLocation\)') { $Scute.Own = 'agnoster' }
$Scute.Inner = $function:prompt

function global:prompt {
  $ok = $global:?
  $code = $global:LASTEXITCODE
  $e, $end = $Scute.Esc, $Scute.Bel
  $out = ''
  if ($Scute.Ran) { $out += "$e]133;D;$(if ($ok) { 0 } elseif ($code) { $code } else { 1 })$end" }
  $here = $ExecutionContext.SessionState.Path.CurrentLocation
  if ($here.Provider.Name -eq 'FileSystem') {
    $path = ($here.ProviderPath -replace '\\', '/' -split '/' | ForEach-Object { [Uri]::EscapeDataString($_) -replace '%3A', ':' }) -join '/'
    $out += "$e]7;file:///$($path.TrimStart('/'))$end"
    $name = Split-Path -Leaf $here.ProviderPath
    $out += "$e]2;$(if ($here.ProviderPath -eq $HOME) { '~' } else { $name })$end"
  }
  # The prompt we wrap asks how the last command went, as we did.
  $global:LASTEXITCODE = $code
  if (-not $ok) { Write-Error 'failed' -ErrorAction Ignore }
  $inner = if ($Scute.Own) { __scute_agnoster (-not $ok -and $Scute.Ran) } else { & $Scute.Inner }
  $global:LASTEXITCODE = $code
  $Scute.Ran = $false
  # PowerShell doesn't draw its prompt again when the window changes size, so nothing may clear it.
  "$out$e]133;A;redraw=0$end$inner$e]133;B$end"
}

# The line is read by PSReadLine through this function: what it gives is about to run.
if ($function:PSConsoleHostReadLine) {
  $Scute.Read = $function:PSConsoleHostReadLine
  function global:PSConsoleHostReadLine {
    $line = & $Scute.Read
    if ("$line".Trim()) {
      $Scute.Ran = $true
      $e, $end = $Scute.Esc, $Scute.Bel
      $title = "$line" -replace '[\x00-\x1f\x7f]', ' '
      [Console]::Write("$e]133;C;cmdline_url=$([Uri]::EscapeDataString("$line"))$end$e]2;$title$end")
    }
    $line
  }
}
