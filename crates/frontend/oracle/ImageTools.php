<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use TYPO3\CMS\Core\Utility\GeneralUtility;

/**
 * Records what the image tools do, so that the Rust replay can stand in for them.
 */
trait ImageTools
{
    /**
     * Wrappers of the binaries that log their arguments, run the real binary and keep its output.
     */
    private function createWrappers(string $path): void
    {
        GeneralUtility::rmdir($path, true);
        GeneralUtility::mkdir_deep($path . 'calls/');
        file_put_contents($path . 'counter', '0');
        $script = <<<'SH'
            #!/bin/sh
            dir=$(dirname "$0")
            name=$(basename "$0")
            n=$(cat "$dir/counter")
            echo $((n + 1)) > "$dir/counter"
            for argument in "$name" "$@"; do printf '%s\0' "$argument"; done > "$dir/calls/$n.argv"
            "/usr/bin/$name" "$@" > "$dir/calls/$n.stdout" 2> "$dir/calls/$n.stderr"
            status=$?
            echo "$status" > "$dir/calls/$n.status"
            cat "$dir/calls/$n.stdout"
            eval "last=\${$#}"
            if [ -f "$last" ]; then cp "$last" "$dir/calls/$n.out"; fi
            exit $status
            SH;
        foreach (['gm', 'convert', 'identify', 'composite'] as $binary) {
            file_put_contents($path . $binary, $script . "\n");
            chmod($path . $binary, 0755);
        }
    }

    /**
     * The executions of the wrappers with the output files they wrote.
     */
    private function executions(string $path): array
    {
        $executions = [];
        $count = (int)file_get_contents($path . 'counter');
        for ($n = 0; $n < $count; $n++) {
            $argv = explode("\0", rtrim((string)file_get_contents($path . 'calls/' . $n . '.argv'), "\0"));
            $output = is_file($path . 'calls/' . $n . '.out') ? (string)file_get_contents($path . 'calls/' . $n . '.out') : null;
            $executions[] = [
                'argv' => $argv,
                'status' => (int)trim((string)file_get_contents($path . 'calls/' . $n . '.status')),
                'stdout' => (string)file_get_contents($path . 'calls/' . $n . '.stdout'),
                'output' => $output === null ? null : base64_encode($output),
            ];
        }
        return $executions;
    }
}
