<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/BackendModulesOracleTest.php';

/**
 * Records the status report of EXT:reports (`system_reports_status`). The test compares the
 * checks that mean the same in the Rust port, see `status_report.rs`.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/StatusReportOracleTest.php
 */
final class StatusReportOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'status-report.json';

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'belog', 'beuser', 'reports', 'redirects', 'install'];

    private const REPORT_FILES = [
        'fileadmin/top.txt' => "Top level\n",
        'fileadmin/documents/manual.txt' => "Manual\n",
        'fileadmin/documents/wrong <b>.png' => "No image\n",
        'fileadmin/documents/2024/tool.exe' => "Tool\n",
        'fileadmin/documents/2024/both.pdf' => "No PDF\n",
        'fileadmin/documents/empty.png' => '',
        'fileadmin/_temp_/cache.txt' => "Temporary\n",
        'second/notes.txt' => "Notes\n",
        'hidden/tool.exe' => "Tool\n",
    ];

    protected function setUp(): void
    {
        parent::setUp();
        foreach (self::REPORT_FILES as $file => $content) {
            GeneralUtility::mkdir_deep(dirname($this->instancePath . '/' . $file));
            file_put_contents($this->instancePath . '/' . $file, $content);
            touch($this->instancePath . '/' . $file, 1700000000);
        }
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_file_storage');
        foreach ([
            [1, 'fileadmin', 'fileadmin/', 1],
            [2, 'Second <b>"storage"</b>', 'second/', 1],
            [3, 'Not browsable', 'hidden/', 0],
            [4, 'Gone', 'nowhere/', 1],
        ] as [$uid, $name, $path, $browsable]) {
            $connection->insert('sys_file_storage', [
                'uid' => $uid,
                'pid' => 0,
                'name' => $name,
                'driver' => 'Local',
                'configuration' => '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sDEF"><language index="lDEF"><field index="basePath"><value index="vDEF">' . $path . '</value></field><field index="pathType"><value index="vDEF">relative</value></field><field index="caseSensitive"><value index="vDEF">1</value></field></language></sheet></data></T3FlexForms>',
                'is_default' => (int)($uid === 1),
                'is_browsable' => $browsable,
                'is_public' => 1,
                'is_writable' => 1,
                'is_online' => 1,
            ]);
        }
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['files'] += self::REPORT_FILES;
        $environment['mtime'] = 1700000000;
        return $environment;
    }

    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_file');
        $files = $connection->executeQuery('SELECT uid, storage, identifier, missing FROM sys_file ORDER BY uid')->fetchAllAssociative();
        $tables = parent::observedTables() + ['sys_file' => $files];
        // the logger of PHP, which the Rust port does not have, also writes to this table
        $tables['sys_log'] = array_values(array_filter($tables['sys_log'], static fn(array $entry): bool => $entry['component'] === ''));
        return $tables;
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $start = static fn(string $username): array => [
            ['GET', $https . '/typo3/login', ['compare' => false]],
            ['POST', $https . '/typo3/login?loginProvider=1433416747', ['compare' => false, 'body' => [
                'login_status' => 'login',
                'username' => $username,
                'p_field' => '',
                'userident' => self::PASSWORD,
                'loginRefresh' => '',
                '__RequestToken' => '{requestToken}',
                'commandLI' => '',
            ]]],
            ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login'], 'compare' => false]],
        ];
        $module = static fn(string $path, array $sql = [], string $host = 'https://localhost'): array => [
            'GET',
            $host . '/typo3/module' . $path . '?token={token:/typo3/module' . $path . '}',
            ['headers' => ['Referer' => $host . '/typo3/main']] + ($sql !== [] ? ['sql' => $sql] : []),
        ];
        $report = static fn(array $sql = [], string $host = 'https://localhost'): array => $module('/system/reports/status', $sql, $host);
        $file = static fn(int $uid, int $storage, string $identifier, int $missing): string =>
            "INSERT INTO sys_file (uid, pid, storage, identifier, name, extension, missing) VALUES ($uid, 0, $storage, '$identifier', 'x', 'txt', $missing)";
        $conflict = static fn(string $uri, string $host, string $path): array => ['uri' => $uri, 'redirect' => ['source_host' => $host, 'source_path' => $path]];
        $registry = static fn(int $uid, string $namespace, string $key, mixed $value): string =>
            "INSERT INTO sys_registry (uid, entry_namespace, entry_key, entry_value) VALUES ($uid, '$namespace', '$key', '" . str_replace("'", "''", serialize($value)) . "')";

        yield 'admin' => [[
            ...$start('admin'),
            // with the listener of EXT:redirects
            ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login']]],
            $report(),
            $module('/help/about'),
            // without HTTPS
            $report([], 'http://localhost'),
            // the empty reference index without and with an update
            $report(['DELETE FROM sys_refindex']),
            $report([$registry(600, 'core', 'sys_refindex_lastUpdate', 1700000000)]),
            $report(["INSERT INTO sys_refindex (hash, tablename, recuid) VALUES ('a', 'pages', 1)"]),
        ]];
        yield 'files' => [[
            ...$start('admin'),
            $report([
                $file(500, 1, '/_temp_/importexport/export <b>.xml', 0),
                $file(501, 2, '/user/_temp_/importexport/export.t3d', 0),
                $file(502, 77, '/_temp_/importexport/unknown.xml', 0),
                $file(503, 1, '/_temp_/importexport/image.png', 0),
                $file(504, 1, '/importexport/other.xml', 0),
                $file(510, 1, '/gone <b>.txt', 1),
                $file(511, 2, '/gone.txt', 1),
                $file(512, 3, '/hidden.txt', 1),
                $file(513, 4, '/nowhere.txt', 1),
            ]),
            $report(array_map(static fn(int $number): string => $file(1000 + $number, 1, '/many/' . $number . '.txt', 1), range(1, 99))),
        ]];
        yield 'redirects' => [[
            ...$start('admin'),
            $report(["INSERT INTO sys_redirect (uid, pid, source_host, source_path, target) VALUES (1, 0, '*', '/a', '/b')"]),
            $report([
                $registry(601, 'tx_redirects', 'conflicting_redirects', [
                    $conflict('https://example.com/<b>path</b>' . str_repeat('/long', 30), 'example.com', '/path "quoted"' . str_repeat('/long', 30)),
                    $conflict('/short', '*', '/short'),
                ]),
            ]),
            $report([$registry(602, 'tx_redirects', 'redirects_check_integrity_last_check', 1700000000)]),
            $report(["UPDATE sys_registry SET entry_value = 'i:4000000000;' WHERE uid = 602"]),
            $report(['UPDATE sys_redirect SET deleted = 1']),
        ]];
        yield 'settings' => [[
            ...$start('admin'),
            $report(["INSERT INTO sys_redirect (uid, pid, source_host, source_path, target) VALUES (1, 0, '*', '/a', '/b')"]),
        ], [], [
            'BE' => ['lockSSL' => true, 'fileDenyPattern' => '\\.php$'],
            'SYS' => ['trustedHostsPattern' => 'localhost', 'fileCreateMask' => '0666', 'folderCreateMask' => '2777', 'features' => ['security.system.enforceAllowedFileExtensions' => false]],
            'GFX' => ['processor_enabled' => false],
            'EXTENSIONS' => ['redirects' => ['showCheckIntegrityInfoInReports' => '0']],
        ]];
        yield 'editor' => [[
            ...$start('editor'),
            $report(),
        ]];
    }
}
