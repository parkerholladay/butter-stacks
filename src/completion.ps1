Register-ArgumentCompleter -Native -CommandName bs, bs.exe -ScriptBlock {
    param($wordToComplete, $commandAst, $cursorPosition)

    $words = @()
    foreach ($element in $commandAst.CommandElements | Select-Object -Skip 1) {
        if ($element.Extent.EndOffset -ge $cursorPosition) {
            if ($element.Extent.EndOffset -eq $cursorPosition -and
                $element -is [System.Management.Automation.Language.StringConstantExpressionAst]) {
                $wordToComplete = $element.Value
            }
            break
        }
        if ($element -is [System.Management.Automation.Language.StringConstantExpressionAst]) {
            $words += $element.Value
        } else {
            $words += $element.Extent.Text
        }
    }

    $PSNativeCommandArgumentPassing = 'Standard'
    $candidates = @(bs __complete @words ([string]$wordToComplete) 2>$null)
    if ($candidates.Count -eq 0) {
        # No pipeline output lets PowerShell fall back to file names.
        return $null
    }
    $candidates | ForEach-Object {
        $text = $_
        if ($text -cmatch '[^A-Za-z0-9_./-]') {
            $text = "'" + [System.Management.Automation.Language.CodeGeneration]::EscapeSingleQuotedStringContent($_) + "'"
        }
        [System.Management.Automation.CompletionResult]::new($text, $_, 'ParameterValue', $_)
    }
}
