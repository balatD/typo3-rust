<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

require_once __DIR__ . '/BackendFilesOracleTest.php';

/**
 * Records what becomes of SVG files that are uploaded, replaced, edited and copied in the backend: only the
 * sanitized content is stored.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/SvgFilesOracleTest.php
 */
final class SvgFilesOracleTest extends BackendFilesOracleTest
{
    protected const FIXTURE = 'svg-files.json';

    /** SVG files can be edited as text. */
    protected function setUp(): void
    {
        $this->configurationToUseInTestInstance['SYS']['textfile_ext'] = 'svg,txt';
        parent::setUp();
    }

    public static function scenarios(): \Generator
    {
        $hostile = '<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"><script>alert(1)</script><a href="javascript:alert(1)"><path d="M0"/></a><image href="https://evil.example/x.png"/></svg>';
        $clean = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>\n";
        $ajax = static fn(string $path, array $body, array $files = []): array => [
            'POST',
            'https://localhost/typo3/ajax' . $path . '?token={token:/typo3/ajax' . $path . '}',
            array_filter(['body' => $body, 'files' => $files]),
        ];
        $upload = static fn(string $name, string $content, string $type = 'image/svg+xml', string $mode = 'cancel'): array => $ajax(
            '/file/process',
            ['data' => ['upload' => [['data' => '1', 'target' => '1:/user_upload/']]], 'overwriteExistingFiles' => $mode],
            ['upload_1' => ['name' => $name, 'type' => $type, 'content' => $content]],
        );
        $commit = static fn(array $data): array => [
            'POST',
            'https://localhost/typo3/file/commit?token={token:/typo3/file/commit}',
            ['headers' => ['Referer' => 'https://localhost/typo3/main'], 'body' => ['data' => $data]],
        ];
        // Files that are refused are left out: Rust has no messages for them yet
        foreach (parent::scenarios() as $name => $scenario) {
            if ($name !== 'admin') {
                continue;
            }
            yield 'svg files' => [[
                ...array_slice($scenario[0], 0, 3),
                $upload('hostile.svg', $hostile),
                $upload('clean.svg', $clean),
                $upload('large.SVG', str_replace('</svg>', str_repeat('<rect width="1" onclick="x"/>', 200) . '</svg>', $hostile)),
                $upload('broken.svg', '<svg><g></svg>'),
                $upload('entity.svg', '<!DOCTYPE svg [<!ENTITY x SYSTEM "file:///etc/passwd">]><svg xmlns="http://www.w3.org/2000/svg"><text>&x;</text></svg>'),
                $upload('clean.svg', $hostile, 'image/svg+xml', 'replace'),
                $upload('clean.svg', $hostile, 'image/svg+xml', 'rename'),
                $commit(['editfile' => [['data' => $hostile, 'target' => '1:/user_upload/clean.svg']]]),
                $commit(['editfile' => [['data' => $clean, 'target' => '1:/user_upload/clean.svg']]]),
                $commit(['editfile' => [['data' => '<svg', 'target' => '1:/user_upload/clean.svg']]]),
                $commit(['newfile' => [['data' => 'new.svg', 'target' => '1:/user_upload/']]]),
                $ajax('/file/process', ['data' => ['copy' => [['data' => '1:/user_upload/hostile.svg', 'target' => '1:/user_upload/sub/']]]]),
            ]];
        }
    }

    /** The checksums of processed files hash the time their original has been written. */
    protected function observedTables(): array
    {
        $tables = parent::observedTables();
        foreach ($tables['sys_file_processedfile'] as &$row) {
            $row['checksum'] = '@checksum';
        }
        return $tables;
    }
}
