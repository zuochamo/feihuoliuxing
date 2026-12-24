# windres always invokes a C preprocessor; this passes the .rc through unchanged.
$f = $args[$args.Count - 1]
Get-Content -Raw -LiteralPath $f