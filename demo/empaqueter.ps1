# Construit le dossier de demonstration de recon.exe : binaire release, jeu d'essai fictif, script, notice,
# dependances relevees par dumpbin et empreintes SHA-256. Rien n'est telecharge (--offline --locked).
#
# Usage, depuis n'importe quel dossier :
#   powershell -NoProfile -File rust\demo\empaqueter.ps1 [-Sortie <dossier>]
# Par defaut le dossier est rust\target\demo-recon ; un dossier existant est refuse, jamais ecrase.
param([string]$Sortie)

$ErrorActionPreference = 'Stop'
$rust = Split-Path -Parent $PSScriptRoot
if (-not $Sortie) { $Sortie = Join-Path $rust 'target\demo-recon' }
if (Test-Path -LiteralPath $Sortie) {
    throw "Le dossier '$Sortie' existe deja : le deplacer ou le retirer avant de reconstruire."
}

# Bibliotheques que recon.exe ne doit pas demander : celles du runtime Visual C++, absentes d'un Windows neuf.
# Le runtime C est lie statiquement (+crt-static, voir rust\.cargo\config.toml).
$runtimeInterdit = '^(vcruntime|msvcp|concrt|ucrtbase|api-ms-win-crt-)'

# Jeu d'essai : les pieces fictives des tests (scripts de parite de crct-backend), sous un nom parlant.
$donnees = [ordered]@{
    'export_sygma.xlsx'   = 'crates\rc-cli\tests\fixtures\rapprochement.xlsx'
    'releve_beac.pdf'     = 'crates\rc-ingest\tests\fixtures\pdf\parent_beac.pdf'
    'referentiel_svt.csv' = 'crates\rc-cli\tests\fixtures\referentiel_svt.csv'
}

function Find-Dumpbin {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswhere)) { throw 'vswhere introuvable : outils de compilation Visual Studio requis.' }
    $vs = & $vswhere -latest -products * -property installationPath
    $outil = Get-ChildItem -Path (Join-Path $vs 'VC\Tools\MSVC') -Recurse -Filter dumpbin.exe |
        Where-Object { $_.FullName -like '*\Hostx64\x64\*' } | Select-Object -First 1
    if (-not $outil) { throw "dumpbin introuvable sous '$vs'." }
    return $outil.FullName
}

Push-Location $rust
try {
    & cargo build --release -j 2 --offline --locked -p rc-cli --bin recon
    if ($LASTEXITCODE -ne 0) { throw "Compilation en echec (code $LASTEXITCODE)." }
} finally {
    Pop-Location
}

$exe = Join-Path $rust 'target\release\recon.exe'
$dumpbin = Find-Dumpbin
$releve = & $dumpbin /nologo /dependents $exe
if ($LASTEXITCODE -ne 0) { throw "dumpbin en echec (code $LASTEXITCODE)." }
$dlls = @($releve | ForEach-Object { $_.Trim() } | Where-Object { $_ -match '\.dll$' } | Sort-Object -Unique)
$interdites = @($dlls | Where-Object { $_ -match $runtimeInterdit })
if ($interdites.Count -gt 0) {
    throw ('recon.exe demande le runtime Visual C++ : ' + ($interdites -join ', ') + '. Rien n''est empaquete.')
}

New-Item -ItemType Directory -Path (Join-Path $Sortie 'donnees') | Out-Null
Copy-Item -LiteralPath $exe -Destination $Sortie
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'demo.cmd'), (Join-Path $PSScriptRoot 'LISEZMOI.txt') -Destination $Sortie
foreach ($nom in $donnees.Keys) {
    Copy-Item -LiteralPath (Join-Path $rust $donnees[$nom]) -Destination (Join-Path $Sortie "donnees\$nom")
}

$texte = @(
    'Bibliotheques dont recon.exe a besoin (dumpbin /dependents), toutes livrees avec Windows :'
    ''
) + ($dlls | ForEach-Object { "  $_" }) + @(
    ''
    'Aucune bibliotheque du runtime Visual C++ (vcruntime, msvcp, ucrt) : le runtime C est lie dans recon.exe.'
)
Set-Content -LiteralPath (Join-Path $Sortie 'DEPENDANCES.txt') -Value $texte -Encoding Ascii

# Empreintes de tous les fichiers du dossier, chemins relatifs, dans l'ordre des chemins
$racine = (Resolve-Path -LiteralPath $Sortie).Path.TrimEnd('\') + '\'
$lignes = Get-ChildItem -LiteralPath $Sortie -Recurse -File |
    ForEach-Object { $_.FullName.Substring($racine.Length) } |
    Sort-Object -CaseSensitive |
    ForEach-Object { (Get-FileHash -LiteralPath (Join-Path $racine $_) -Algorithm SHA256).Hash.ToLowerInvariant() + '  ' + $_ }
Set-Content -LiteralPath (Join-Path $Sortie 'SHA256SUMS.txt') -Value $lignes -Encoding Ascii

Write-Output "Dossier de demonstration pret : $Sortie"
Write-Output ("recon.exe : {0} octets, SHA-256 {1}" -f (Get-Item -LiteralPath $exe).Length, (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant())
