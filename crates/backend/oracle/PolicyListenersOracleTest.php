<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use Symfony\Component\Yaml\Yaml;
use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/BackendModulesOracleTest.php';
require_once __DIR__ . '/Extensions/rust_oracle_search/Classes/Listeners.php';

/**
 * Records listeners of an extension for Content Security Policies and downloads of records.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/PolicyListenersOracleTest.php
 */
final class PolicyListenersOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'policy-listeners.json';

    protected array $testExtensionsToLoad = ['crates/backend/oracle/Extensions/rust_oracle_search'];

    protected array $configurationToUseInTestInstance = [
        'FE' => ['cacheHash' => ['enforceValidation' => false]],
        'SYS' => [
            'sitename' => 'Rust listeners',
            'caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]],
        ],
    ];

    private const POLICY = 'typo3conf/sites/modules/csp.yaml';

    protected function setUp(): void
    {
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('tt_content');
        foreach (['=1+1', 'Second', 'Third'] as $index => $header) {
            $connection->insert('tt_content', ['uid' => 200 + $index, 'pid' => 14, 'sorting' => $index + 1, 'CType' => 'text', 'header' => $header]);
        }
        $connection->update('sys_template', ['config' => '
            config.inlineStyle2TempFile = 0
            page = PAGE
            page.10 = TEXT
            page.10.value = Page
            config.removeDefaultJS = 0
            page.jsInline.10 = TEXT
            page.jsInline.10.value = console.log("inline");
            plain = PAGE
            plain.typeNum = 1
            plain.10 = TEXT
            plain.10.value = Nothing inline
        '], ['pid' => 1]);
        file_put_contents($this->instancePath . '/' . self::POLICY, Yaml::dump(['enforce' => true, 'report' => ['reportingUrl' => false]], 99, 2));
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['files'][self::POLICY] = file_get_contents($this->instancePath . '/' . self::POLICY);
        return $environment;
    }

    protected function observedTables(): array
    {
        $tables = parent::observedTables();
        // the logger of PHP, which the Rust port does not have, also writes to this table
        $tables['sys_log'] = array_values(array_filter($tables['sys_log'], static fn(array $entry): bool => $entry['component'] === ''));
        return $tables;
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $headers = ['headers' => ['Referer' => $https . '/typo3/main']];
        $start = [
            ['GET', $https . '/typo3/login', []],
            ['GET', $https . '/typo3/login?policy=none', []],
            ['GET', $https . '/typo3/login?nonce=0', []],
            ['GET', $https . '/typo3/login', ['compare' => false]],
            ['POST', $https . '/typo3/login?loginProvider=1433416747', ['compare' => false, 'body' => [
                'login_status' => 'login',
                'username' => 'admin',
                'p_field' => '',
                'userident' => self::PASSWORD,
                'loginRefresh' => '',
                '__RequestToken' => '{requestToken}',
                'commandLI' => '',
            ]]],
            ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login'], 'compare' => false]],
        ];
        $get = static fn(string $route, string $query = '', array $options = []): array => ['GET', $https . '/typo3/' . $route . '?token={token:/typo3/' . $route . '}' . ($query !== '' ? '&' . $query : ''), $options + $headers];
        $post = static fn(string $route, array $body, array $options = []): array => ['POST', $https . '/typo3/' . $route . '?token={token:/typo3/' . $route . '}', $options + $headers + ['body' => $body]];
        $page = static fn(string $query): array => ['GET', $https . '/' . $query, []];

        yield 'policies' => [[
            ...$start,
            // the page is cached with what the first request decides
            $page('?nonce=1'),
            $page('?nonce=1'),
            $page(''),
            $page('?nonce=0'),
            $page('?policy=none'),
            $page('?type=1'),
            $page('?type=1&nonce=1'),
            $page('missing'),
        ]];
        yield 'cached without a nonce' => [[$page('?nonce=0'), $page(''), $page('?nonce=1')]];
        $uuid = static fn(int $number): string => sprintf('00000000-0000-4000-8000-%012d', $number);
        $report = static fn(int $number, string $scope, string $directive, string $blocked = 'https://blocked.example.org/a.mp4'): string => "INSERT INTO sys_http_report (uuid, status, created, changed, type, scope, request_time, meta, details, summary) VALUES ('" . $uuid($number) . "', 0, 1700000000, 1700000000, 'csp-report', '" . $scope . "', " . $number . ", '{\"addr\":\"127.0.0.0\",\"agent\":\"x\"}', '" . json_encode(['document-uri' => 'https://localhost/', 'violated-directive' => $directive, 'effective-directive' => $directive, 'blocked-uri' => $blocked, 'disposition' => 'enforce', 'status-code' => 200]) . "', 'summary" . $number . "')";
        $control = static fn(array $body, array $options = []): array => $post('ajax/security/csp/control', $body, $options);
        yield 'reports' => [[
            ...$start,
            $control(['action' => 'fetchReports'], ['sql' => [$report(1, 'backend', 'media-src'), $report(2, 'frontend.modules', 'media-src'), $report(3, 'backend', 'img-src'), $report(4, 'backend', 'font-src', 'https://fonts.gstatic.com/a.woff')]]),
            $control(['action' => 'handleReport', 'uuid' => $uuid(1)]),
            $control(['action' => 'handleReport', 'uuid' => $uuid(2)]),
            $control(['action' => 'handleReport', 'uuid' => $uuid(3)]),
            $control(['action' => 'handleReport', 'uuid' => $uuid(4)]),
        ]];

        $content = ['table' => 'tt_content', 'id' => '14', 'csv' => ['delimiter' => ',', 'quote' => '"'], 'json' => ['meta' => 'full']];
        $presets = ["UPDATE pages SET TSconfig = 'mod.web_list.downloadPresets.tt_content {\n1.label = Removed\n1.columns = uid\n1.identifier = removed\n2.label = Kept\n2.columns = CType\n2.identifier = kept\n}' WHERE uid = 14"];
        yield 'downloads' => [[
            ...$start,
            $get('module/content/records', 'id=14', ['compare' => false]),
            $get('ajax/record/download/settings', 'table=tt_content&id=14', ['sql' => $presets]),
            $get('ajax/record/download/settings', 'table=pages&id=14'),
            $post('record/download', $content + ['format' => 'csv']),
            $post('record/download', $content + ['format' => 'json']),
            $post('record/download', $content + ['format' => 'csv', 'preset' => 'listener']),
            $post('record/download', $content + ['format' => 'csv', 'preset' => 'removed']),
            $post('record/download', $content + ['format' => 'csv', 'preset' => 'kept']),
            $post('record/download', $content + ['format' => 'csv', 'filename' => 'fail.csv']),
        ]];
    }
}
