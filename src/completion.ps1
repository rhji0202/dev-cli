Register-ArgumentCompleter -Native -CommandName dev,dev.exe -ScriptBlock {
    param($wordToComplete, $commandAst, $cursorPosition)
    $node = ConvertFrom-Json @'
#COMMAND_TREE#
'@
    $positionals = 0
    $expectValue = $false
    foreach ($element in $commandAst.CommandElements | Select-Object -Skip 1) {
        if ($element.Extent.StartOffset -ge $cursorPosition -or
            ($wordToComplete -and $element.Extent.EndOffset -ge $cursorPosition)) { break }
        if ($expectValue) { $expectValue = $false; continue }
        $token = $element.Extent.Text
        if ($node.valued -ccontains $token) { $expectValue = $true; continue }
        if ($token.StartsWith('-')) { continue }
        if ($positionals -lt $node.required) { $positionals++; continue }
        $child = $node.commands.PSObject.Properties[$token]
        if ($child) { $node = $child.Value; $positionals = 0 }
    }
    if ($expectValue) { return }
    $names = @($node.options)
    if ($positionals -ge $node.required) {
        $names += @($node.commands.PSObject.Properties | ForEach-Object Name)
    } else {
        $names += @($node.choices)
    }
    foreach ($name in $names) {
        if ($name -and $name.StartsWith($wordToComplete, [StringComparison]::OrdinalIgnoreCase)) {
            $type = if ($name.StartsWith('-')) { 'ParameterName' } else { 'ParameterValue' }
            [System.Management.Automation.CompletionResult]::new($name, $name, $type, $name)
        }
    }
}
