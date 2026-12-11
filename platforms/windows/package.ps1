[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Engine,
    [Parameter(Mandatory)][string]$Runtime,
    [Parameter(Mandatory)][string]$Destination
)

$ErrorActionPreference = 'Stop'
$source = $PSScriptRoot
$project = Join-Path $source 'DelphiScribe.csproj'
$engineFile = (Resolve-Path -LiteralPath $Engine).ProviderPath
$runtimeDir = (Resolve-Path -LiteralPath $Runtime).ProviderPath
if (!(Test-Path -LiteralPath $engineFile -PathType Leaf)) {
    throw 'Provide a built Windows x64 inference engine.'
}
$required = @('transcribe.dll', 'ggml.dll', 'ggml-base.dll', 'contract.json')
foreach ($file in $required) {
    if (!(Test-Path -LiteralPath (Join-Path $runtimeDir $file) -PathType Leaf)) {
        throw "The native runtime is missing $file."
    }
}
if (!(Test-Path -LiteralPath (Join-Path $runtimeDir 'licenses') -PathType Container)) {
    throw 'The native runtime is missing its licenses directory.'
}

[void](New-Item -ItemType Directory -Path $Destination -Force)
$destinationPath = (Resolve-Path -LiteralPath $Destination).ProviderPath
$name = 'DelphiScribe-windows-x64'
$stageRoot = Join-Path $destinationPath ('.delphiscribe-' + [guid]::NewGuid().ToString('N'))
$stage = Join-Path $stageRoot $name
try {
    & dotnet publish $project --configuration Release --runtime win-x64 --self-contained true -p:ContinuousIntegrationBuild=true --output $stage
    if ($LASTEXITCODE -ne 0) {
        throw 'The Windows frontend did not build.'
    }

    Copy-Item -LiteralPath $engineFile -Destination (Join-Path $stage 'delphiscribe-engine.exe')
    $runtimeDestination = Join-Path $stage 'runtime'
    [void](New-Item -ItemType Directory -Path $runtimeDestination)
    Get-ChildItem -LiteralPath $runtimeDir -Filter '*.dll' -File | Copy-Item -Destination $runtimeDestination
    Copy-Item -LiteralPath (Join-Path $runtimeDir 'licenses') -Destination $runtimeDestination -Recurse
    Copy-Item -LiteralPath (Join-Path $runtimeDir 'contract.json') -Destination $runtimeDestination
    foreach ($dll in $required | Where-Object { $_.EndsWith('.dll') }) {
        Copy-Item -LiteralPath (Join-Path $runtimeDir $dll) -Destination $stage
    }
    Copy-Item -LiteralPath (Join-Path $source 'README.md') -Destination (Join-Path $stage 'Readme.md')
    $assetReadme = Join-Path (Split-Path (Split-Path $source)) 'assets/README.md'
    Copy-Item -LiteralPath $assetReadme -Destination (Join-Path $stage 'sounds/Attribution.md')
    $docs = Join-Path (Split-Path (Split-Path $source)) 'docs'
    Copy-Item -LiteralPath (Join-Path $docs 'windows.html') -Destination (Join-Path $stage 'Getting Started.html')
    Copy-Item -LiteralPath (Join-Path $docs 'desktop.css') -Destination $stage

    $zipName = "$name.zip"
    $zip = Join-Path $stageRoot $zipName
    $firstZipTimestamp = [datetime]::new(1980, 1, 1)
    Get-ChildItem -LiteralPath $stage -Recurse | Where-Object { $_.LastWriteTime -lt $firstZipTimestamp } | ForEach-Object {
        $_.LastWriteTime = $firstZipTimestamp
    }
    Compress-Archive -LiteralPath $stage -DestinationPath $zip
    $sha = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    "$sha  $zipName" | Set-Content -LiteralPath (Join-Path $stageRoot "$zipName.sha256") -Encoding ascii

    $outputStage = Join-Path $destinationPath $name
    if (Test-Path -LiteralPath $outputStage) {
        # Archive an earlier stage under the owned temporary directory before replacing it.
        Move-Item -LiteralPath $outputStage -Destination (Join-Path $stageRoot 'previous')
    }
    Move-Item -LiteralPath $stage -Destination $outputStage
    Move-Item -LiteralPath $zip -Destination (Join-Path $destinationPath $zipName) -Force
    Move-Item -LiteralPath (Join-Path $stageRoot "$zipName.sha256") -Destination $destinationPath -Force
    Write-Output (Join-Path $destinationPath $zipName)
}
finally {
    if (Test-Path -LiteralPath $stageRoot) {
        Remove-Item -LiteralPath $stageRoot -Recurse -Force
    }
}
