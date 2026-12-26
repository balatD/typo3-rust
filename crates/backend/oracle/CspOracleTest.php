<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Utility\GeneralUtility;
use Symfony\Component\Yaml\Yaml;
use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/BackendModulesOracleTest.php';

/**
 * Records the module of the Content Security Policy (`content_security_policy`) with its AJAX
 * endpoint, the reporting endpoints of backend and frontend, and the policies in the headers of
 * both, before and after resolutions were accepted.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/CspOracleTest.php
 */
final class CspOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'csp.json';

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'belog', 'beuser'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust Policies',
            'systemMaintainers' => [1],
            // the testing framework has no page cache
            'caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]],
        ],
    ];

    /**
     * `csp.yaml` by site; the root pages are 101, 102, …
     */
    private const SITES = [
        'enforce' => ['enforce' => true],
        'report' => ['report' => true, 'enforce' => false],
        'both' => [
            'enforce' => [
                'inheritDefault' => false,
                'includeResolutions' => false,
                'reportingUrl' => 'https://csp.example.org/collect?a=b&c=d',
                'mutations' => [
                    ['mode' => 'set', 'directive' => 'default-src', 'sources' => ["'self'", 'https:', '*.cdn.example.org', 'https://*.media.example.org', "'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU='"]],
                    ['mode' => 'extend', 'directive' => 'script-src', 'sources' => ["'nonce-proxy'", "'strict-dynamic'"]],
                    ['mode' => 'append', 'directive' => 'img-src', 'sources' => ['data:', 'data:', 'image.example.org']],
                    ['mode' => 'inherit-again', 'directive' => 'img-src'],
                    ['mode' => 'inherit-once', 'directive' => 'worker-src'],
                    ['mode' => 'reduce', 'directive' => 'worker-src', 'sources' => ['https:']],
                    ['mode' => 'extend', 'directive' => 'font-src', 'sources' => ['*']],
                    ['mode' => 'remove', 'directive' => 'font-src'],
                    ['mode' => 'set', 'directive' => 'frame-src', 'sources' => ['*', "'none'"]],
                    ['mode' => 'set', 'directive' => 'upgrade-insecure-requests'],
                    ['mode' => 'set', 'directive' => 'form-action', 'sources' => ["'report-sample'"]],
                ],
            ],
            'report' => [
                'reportingUrl' => false,
                'packages' => ['*' => true, 'typo3/cms-frontend' => false],
                'mutations' => [['mode' => 'extend', 'directive' => 'object-src', 'sources' => ["'none'"]]],
            ],
        ],
        'inactive' => ['active' => false, 'enforce' => true],
        'nonce' => ['enforce' => true, 'behavior' => ['useNonce' => true]],
        'hash' => ['enforce' => true, 'behavior' => ['useNonce' => false, 'useHash' => true]],
        'weak' => ['enforce' => true, 'mutations' => [
            ['mode' => 'extend', 'directive' => 'script-src', 'sources' => ["'unsafe-inline'"]],
            ['mode' => 'extend', 'directive' => 'style-src', 'sources' => ["'unsafe-inline'"]],
        ]],
        'default' => [],
        'files' => ['enforce' => true, 'mutations' => [
            ['mode' => 'extend', 'directive' => 'script-src', 'sources' => [
                '\'hash-proxy-{"type":"sha256","glob":"fileadmin/hashes/log[a-z]*.js"}\'',
                '\'hash-proxy-{"type":"sha384","glob":"fileadmin/hashes/*"}\'',
                '\'hash-proxy-{"type":"sha256","resources":["EXT:backend/Resources/Public/JavaScript/viewport.js","EXT:backend/Resources/Public/JavaScript/login.js","EXT:backend/Resources/Public/JavaScript/login.js"]}\'',
            ]],
            ['mode' => 'extend', 'directive' => 'style-src', 'sources' => ['\'hash-proxy-{"type":"sha512","glob":"fileadmin/*/style.css"}\'']],
        ]],
    ];

    private const HASHED_FILES = [
        'fileadmin/hashes/login.js' => 'console.log("login");',
        'fileadmin/hashes/logout.js' => 'console.log("logout");',
        'fileadmin/hashes/log.js' => 'console.log("not matched");',
        'fileadmin/hashes/copy.js' => 'console.log("login");',
        'fileadmin/hashes/style.css' => 'b { color: red; }',
        'fileadmin/hashes/.hidden.js' => 'console.log("hidden");',
        'fileadmin/hashes/folder/style.css' => 'b { color: blue; }',
    ];

    private const TYPOSCRIPT = '
        config.inlineStyle2TempFile = 0
        config.removeDefaultJS = 0
        page = PAGE
        page.10 = TEXT
        page.10.value = Page <b>content</b>
        page.jsInline.10 = TEXT
        page.jsInline.10.value = console.log("inline");
        page.cssInline.10 = TEXT
        page.cssInline.10.value = b { color: red; }
        page.includeJS.shared = EXT:backend/Resources/Public/JavaScript/login.js
        plain = PAGE
        plain.typeNum = 1
        plain.10 = TEXT
        plain.10.value = Nothing inline
        dynamic = PAGE
        dynamic.typeNum = 2
        dynamic.10 = COA_INT
        dynamic.10.10 = TEXT
        dynamic.10.10.value = Not cached
        dynamic.jsInline.10 = TEXT
        dynamic.jsInline.10.value = console.log("dynamic");
        uncached = PAGE
        uncached.typeNum = 3
        uncached.config.no_cache = 1
        uncached.10 = TEXT
        uncached.10.value = Never cached
        lib.asset = FLUIDTEMPLATE
        lib.asset.template = TEXT
        lib.asset.template.value = <f:asset.script identifier="a" useNonce="1">console.log("asset");</f:asset.script><f:asset.css identifier="b" useNonce="1">b { color: blue; }</f:asset.css>Assets
        asset = PAGE
        asset.typeNum = 4
        asset.10 < lib.asset
        dynamicAsset = PAGE
        dynamicAsset.typeNum = 5
        dynamicAsset.10 = COA_INT
        dynamicAsset.10.10 < lib.asset
    ';

    protected function setUp(): void
    {
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        $connection->insert('be_users', ['uid' => 3, 'username' => 'admin2', 'admin' => 1]);
        foreach (array_keys(self::SITES) as $index => $name) {
            $uid = 101 + $index;
            $connection->insert('pages', ['uid' => $uid, 'pid' => 0, 'title' => 'Site ' . $name, 'slug' => '/', 'is_siteroot' => 1, 'doktype' => 1, 'perms_userid' => 1, 'perms_user' => 31]);
            $connection->insert('sys_template', ['uid' => $uid, 'pid' => $uid, 'title' => $name, 'root' => 1, 'clear' => 3, 'config' => self::TYPOSCRIPT]);
            $base = 'https://' . $name . '.example.com/';
            $this->writeSiteConfiguration(
                $name,
                $this->buildSiteConfiguration($uid, $base),
                [
                    $this->buildDefaultLanguageConfiguration('EN', $base),
                    $this->buildLanguageConfiguration('DE', $base . 'de/', ['EN']),
                ],
            );
            file_put_contents($this->instancePath . '/' . self::policyFile($name), Yaml::dump(self::SITES[$name], 99, 2));
        }
        $connection->update('sys_template', ['config' => self::TYPOSCRIPT], ['pid' => 1]);
        foreach (self::HASHED_FILES as $file => $content) {
            GeneralUtility::mkdir_deep(dirname($this->instancePath . '/' . $file));
            file_put_contents($this->instancePath . '/' . $file, $content);
        }
    }

    private static function policyFile(string $site): string
    {
        return 'typo3conf/sites/' . $site . '/csp.yaml';
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['files'] += self::HASHED_FILES;
        foreach (array_keys(self::SITES) as $name) {
            $environment['sites'][$name] = file_get_contents($this->instancePath . '/typo3conf/sites/' . $name . '/config.yaml');
            $environment['files'][self::policyFile($name)] = file_get_contents($this->instancePath . '/' . self::policyFile($name));
        }
        return $environment;
    }

    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_http_report');
        $tables = parent::observedTables();
        // the logger of PHP, which the Rust port does not have, also writes to this table
        $tables['sys_log'] = array_values(array_filter($tables['sys_log'], static fn(array $entry): bool => $entry['component'] === ''));
        $tables['sys_http_report'] = $connection->executeQuery('SELECT request_time, status, changed, scope, meta, details, summary, type FROM sys_http_report ORDER BY request_time, rowid')->fetchAllAssociative();
        $tables['sys_csp_resolution'] = $connection->executeQuery('SELECT * FROM sys_csp_resolution ORDER BY summary')->fetchAllAssociative();
        return $tables;
    }

    private static function uuid(int $number): string
    {
        return sprintf('00000000-0000-4000-8000-%012d', $number);
    }

    private static function report(int $number, string $scope, string $directive, string $blocked, int $created, int $status = 0, array $details = [], ?string $summary = null): string
    {
        $details = ['document-uri' => 'https://localhost/typo3/main', 'effective-directive' => $directive, 'blocked-uri' => $blocked, 'disposition' => 'enforce', 'line-number' => 5] + $details;
        $values = [
            self::uuid($number), $status, $created, $created, 'csp-report', $scope, 1700000000000000 + $number,
            json_encode(['addr' => '127.0.0.0', 'agent' => 'Browser <b>']), json_encode($details),
            $summary ?? sha1($scope . $directive . $blocked),
        ];
        return 'INSERT INTO sys_http_report (uuid, status, created, changed, type, scope, request_time, meta, details, summary) VALUES ('
            . implode(', ', array_map(static fn(mixed $value): string => is_int($value) ? (string)$value : "'" . str_replace("'", "''", $value) . "'", $values)) . ')';
    }

    private static function summary(string $scope, string $directive, string $blocked): string
    {
        return sha1($scope . $directive . $blocked);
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
        $module = [
            'GET',
            $https . '/typo3/module/content/security/policy?token={token:/typo3/module/content/security/policy}',
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $control = '/typo3/ajax/security/csp/control';
        $ajax = static fn(array $body, array $sql = [], string $method = 'POST'): array => [
            $method,
            $https . $control . '?token={token:' . $control . '}',
            ($method === 'POST' ? ['body' => $body] : []) + ($sql !== [] ? ['sql' => $sql] : []),
        ];
        $fetch = static fn(string $scope = '', array $sql = []): array => $ajax(['action' => 'fetchReports', 'scope' => $scope], $sql);
        $handle = static fn(int $number): array => $ajax(['action' => 'handleReport', 'uuid' => self::uuid($number)]);
        $accept = static fn(string $scope, int $suggestion, array $summaries): array => $ajax([
            'action' => 'mutateReport',
            'scope' => $scope,
            'hmac' => '{json:' . $suggestion . '.hmac}',
            'suggestion' => '{json:' . $suggestion . '}',
            'summaries' => $summaries,
        ]);
        $page = static fn(string $site, string $path = ''): array => ['GET', 'https://' . $site . '.example.com/' . $path];
        $violation = static fn(array $report = []): string => json_encode(['csp-report' => $report + [
            'document-uri' => $https . '/typo3/module/web/layout?token=abc&id=1&a[b]=c%20d',
            'referrer' => $https . '/typo3/main?token=abc',
            'violated-directive' => 'img-src',
            'original-policy' => "default-src 'self'",
            'disposition' => 'enforce',
            'blocked-uri' => 'https://evil.example.net/<script>alert(1)</script>.png?token=abc&x=1#fragment',
            'script-sample' => '<img src=x onerror=alert(1)>',
        ]]);
        $send = static fn(string $url, string $body, array $options = []): array => [
            $options['method'] ?? 'POST',
            $url,
            ['headers' => ['Content-Type' => $options['type'] ?? 'application/csp-report', 'User-Agent' => 'Browser <b>"x"</b>'], 'rawBody' => $body]
                + (isset($options['ip']) ? ['server' => ['REMOTE_ADDR' => $options['ip']]] : []),
        ];

        $backend = static fn(string $directive, string $blocked): string => self::summary('backend', $directive, $blocked);
        yield 'module' => [[
            ...$start('admin'),
            $module,
            $fetch(),
            $fetch('', [
                self::report(1, 'backend', 'img-src', 'https://images.example.org:8443/a/b.png?x=1#y', 1700000010),
                self::report(2, 'backend', 'img-src', 'https://images.example.org:8443/a/b.png?x=1#y', 1700000020, 0, ['script-sample' => '<b>sample</b>']),
                self::report(3, 'backend', 'script-src-elem', 'inline', 1700000030),
                self::report(4, 'backend', 'script-src', 'https://example.org/a.js', 1700000040),
                self::report(5, 'backend', 'style-src-elem', 'http://user:pass@styles.example.org/', 1700000050),
                self::report(6, 'frontend.enforce', 'font-src', 'https://fonts.example.org/a.woff', 1700000060),
                self::report(7, 'frontend.gone', 'connect-src', 'wss://socket.example.org', 1700000070),
                self::report(8, 'frontend', 'media-src', '//media.example.org/a.mp4', 1700000080),
                self::report(9, 'backend', 'unknown-src', 'https://example.org/', 1700000090),
                self::report(10, 'backend', 'frame-src', 'data', 1700000100),
                self::report(11, 'backend', 'img-src', 'https://muted.example.org/', 1700000110),
                self::report(12, 'backend', 'img-src', 'https://muted.example.org/', 1700000120, 2),
                self::report(13, 'backend', 'connect-src', 'https://paths.example.org/a;sandbox,b/%3C?q', 1700000130),
                self::report(14, 'backend', 'img-src', 'https://bücher.example/ä.png', 1700000140),
                self::report(15, 'backend', 'img-src', 'https://*.example.org/x', 1700000150),
            ]),
            $fetch('backend'),
            $fetch('frontend'),
            $fetch('frontend.enforce'),
            $fetch('unknown'),
            ...array_map($handle, range(1, 15)),
            $handle(99),
            $ajax(['action' => 'handleReport', 'uuid' => 'nothing']),
            $ajax(['action' => 'handleReport']),
            $ajax(['action' => 'muteReport', 'summaries' => [$backend('script-src-elem', 'inline')]]),
            $ajax(['action' => 'muteReport', 'summaries' => ['unknown']]),
            $ajax(['action' => 'muteReport', 'summaries' => 'text']),
            $ajax(['action' => 'muteReport']),
            $ajax(['action' => 'deleteReport', 'summaries' => [$backend('script-src', 'https://example.org/a.js'), $backend('frame-src', 'data')]]),
            $fetch('backend'),
            $ajax(['action' => 'deleteReports', 'scope' => 'frontend']),
            $fetch(),
            $ajax(['action' => 'deleteReports', 'scope' => '']),
            $fetch(),
            $ajax(['action' => 'unknown']),
            $ajax(['other' => 'unknown']),
            $ajax([], [], 'GET'),
        ]];

        $image = 'https://images.example.org/a/b.png';
        yield 'resolutions of the backend' => [[
            ...$start('admin'),
            [$module[0], $module[1], $module[2] + ['sql' => [
                self::report(1, 'backend', 'img-src', $image, 1700000010),
                self::report(2, 'backend', 'img-src', $image, 1700000020),
                self::report(3, 'backend', 'script-src-elem', 'https://maps.googleapis.com/maps/api.js', 1700000030),
                self::report(4, 'backend', 'object-src', 'https://maps.googleapis.com/maps/api.js', 1700000040),
                self::report(5, 'backend', 'connect-src', 'https://sub.fonts.gstatic.com/x', 1700000050),
                self::report(6, 'backend', 'font-src', 'https://fonts.example.org/a;b,c.woff', 1700000060),
            ]]],
            $handle(1),
            // a signature that does not match, or none
            $ajax(['action' => 'mutateReport', 'scope' => 'backend', 'hmac' => str_repeat('0', 40), 'suggestion' => '{json:0}', 'summaries' => [$backend('img-src', $image)]]),
            $handle(1),
            $ajax(['action' => 'mutateReport', 'scope' => 'backend', 'hmac' => '{json:0.hmac}', 'suggestion' => ['identifier' => 'x', 'collection' => ['mutations' => [['mode' => 'set', 'directive' => 'script-src', 'sources' => ['*']]]]], 'summaries' => [$backend('img-src', $image)]]),
            $handle(1),
            $ajax(['action' => 'mutateReport', 'scope' => 'backend', 'suggestion' => '{json:0}', 'summaries' => [$backend('img-src', $image)]]),
            $ajax(['action' => 'mutateReport', 'scope' => 'backend', 'hmac' => 'x', 'suggestion' => ['identifier' => ''], 'summaries' => []]),
            $ajax(['action' => 'mutateReport', 'scope' => 'backend', 'hmac' => 'x', 'suggestion' => ['identifier' => 'x', 'priority' => '11'], 'summaries' => []]),
            $ajax(['action' => 'mutateReport', 'scope' => 'backend', 'hmac' => 'x', 'suggestion' => ['identifier' => 'x', 'collection' => ['mutations' => [['mode' => 'x', 'directive' => 'img-src']]]], 'summaries' => []]),
            $handle(1),
            $accept('unknown', 0, [$backend('img-src', $image)]),
            $handle(1),
            // without a report nothing changes
            $accept('backend', 0, ['unknown']),
            $module,
            $handle(1),
            $accept('backend', 0, [$backend('img-src', $image), 'unknown']),
            $module,
            $handle(1),
            $accept('backend', 0, [$backend('img-src', $image)]),
            $fetch(),
            $handle(6),
            $accept('backend', 0, [$backend('font-src', 'https://fonts.example.org/a;b,c.woff')]),
            $handle(4),
            $handle(5),
            $handle(3),
            $accept('backend', 0, [$backend('script-src-elem', 'https://maps.googleapis.com/maps/api.js')]),
            $handle(3),
            // a policy that allows everything the suggestion has
            $handle(5),
            $accept('backend', 0, [$backend('connect-src', 'https://sub.fonts.gstatic.com/x')]),
            $handle(5),
            $module,
            $fetch(),
        ]];

        $socket = 'https://socket.example.org/a';
        $sites = [];
        foreach (['enforce', 'report', 'both', 'default'] as $index => $site) {
            $sites[] = self::report(20 + $index, 'frontend.' . $site, 'connect-src', $socket, 1700000200 + $index);
        }
        $steps = [];
        foreach (['enforce', 'report', 'both', 'default'] as $index => $site) {
            $steps[] = $handle(20 + $index);
            $steps[] = $accept('frontend.' . $site, 0, [self::summary('frontend.' . $site, 'connect-src', $socket)]);
            $steps[] = $page($site);
        }
        yield 'resolutions of the frontend' => [[
            ...$start('admin'),
            $page('enforce'),
            [$module[0], $module[1], $module[2] + ['sql' => [...$sites, self::report(30, 'frontend', 'connect-src', $socket, 1700000300)]]],
            ...$steps,
            $handle(30),
            $accept('frontend', 0, [self::summary('frontend', 'connect-src', $socket)]),
            $page('enforce', 'de/'),
        ]];

        $pages = [];
        foreach (array_keys(self::SITES) as $site) {
            array_push($pages, $page($site), $page($site), $page($site, '?type=1'), $page($site, '?type=1'), $page($site, '?type=2'), $page($site, '?type=2'), $page($site, '?type=3'), $page($site, '?type=4'), $page($site, '?type=4'), $page($site, '?type=5'), $page($site, '?type=5'));
        }
        yield 'policies of the frontend' => [[...$pages, $page('enforce', 'de/'), $page('enforce', 'missing'), $page('nonce', 'missing')]];
        yield 'policies of the frontend with features' => [[
            $page('default'), $page('default', '?type=1'), $page('enforce'), $page('report'), $page('inactive'),
            ['GET', 'https://localhost/'],
            ['GET', 'https://localhost/de/missing'],
        ], [], ['SYS' => ['features' => ['security.frontend.enforceContentSecurityPolicy' => true, 'security.frontend.reportContentSecurityPolicy' => true]]]];

        yield 'hashes of files' => [[$page('files'), $page('files', '?type=1')]];

        foreach (['BE' => 'backend', 'FE' => 'frontend'] as $scope => $name) {
            $open = $scope === 'BE' ? ['GET', $https . '/typo3/login', ['compare' => false]] : $page('enforce');
            $base = $scope === 'BE' ? $https . '/typo3/@http-reporting?csp=report' : 'https://enforce.example.com/@http-reporting?csp=report';
            yield 'endpoint of the ' . $name => [[
                $open,
                $send('{reportUri}', $violation()),
                $send('{reportUri}', $violation(), ['ip' => '2001:db8:1:2:3:4:5:6']),
                $send('{reportUri}', $violation(['violated-directive' => 'x', 'effective-directive' => 'style-src-attr', 'blocked-uri' => 'inline', 'document-uri' => 'about', 'referrer' => ''])),
                $send('{reportUri}', $violation(['blocked-uri' => 'chrome-extension://abc/x?token=1&b=2', 'document-uri' => 'http://a:b:c/?x', 'script-sample' => ['a' => 1.5, 'b' => null]])),
                $send('{reportUri}', json_encode(['csp-report' => []])),
                $send('{reportUri}', json_encode(['other' => 1])),
                $send('{reportUri}', '"text"'),
                $send('{reportUri}', '[]'),
                $send('{reportUri}', json_encode(['csp-report' => 'text'])),
                $send('{reportUri}', $violation(['blocked-uri' => ['x']])),
                $send('{reportUri}', 'no json'),
                $send('{reportUri}', ''),
                $send('{reportUri}', str_repeat('[', 15) . str_repeat(']', 15)),
                $send('{reportUri}', str_repeat('[', 16) . str_repeat(']', 16)),
                // without a signature, with a wrong one
                $send($base, $violation()),
                $send($base . '&requestTime=1700000000000000&requestHash=' . str_repeat('0', 40), $violation()),
                $send($base . '&requestTime[]=1&requestHash[]=2', $violation()),
                $send('{reportUri}0', $violation()),
                // no reports
                $send('{reportUri}', $violation(), ['type' => 'application/json']),
                $send('{reportUri}', $violation(), ['type' => 'application/csp-report; charset=utf-8']),
                $send('{reportUri}', $violation(), ['method' => 'PUT']),
                ['GET', $base],
            ]];
            yield 'other endpoint of the ' . $name => [[
                $open,
                $send($base, $violation()),
            ], [], [$scope => ['contentSecurityPolicyReportingUrl' => 'https://csp.example.org/<x>?a=b']]];
            yield 'no endpoint of the ' . $name => [[
                $open,
                $send($base, $violation()),
            ], [], [$scope => ['contentSecurityPolicyReportingUrl' => '0']]];
        }
        yield 'module with settings' => [[
            ...$start('admin'),
            $module,
        ], [], [
            'SYS' => ['features' => ['security.frontend.enforceContentSecurityPolicy' => true]],
            'BE' => ['contentSecurityPolicyReportingUrl' => 'https://csp.example.org/<b>'],
        ]];
        yield 'reports without a site' => [[
            ['GET', 'https://localhost/', []],
            $send($https . '/@http-reporting?csp=report', $violation()),
            $send('https://default.example.com/@http-reporting?csp=report', $violation()),
            $send('https://report.example.com/de/@http-reporting?csp=report', $violation()),
        ]];
        foreach (['editor', 'admin2'] as $user) {
            yield $user => [[
                ...$start($user),
                $module,
                $fetch('', [self::report(1, 'backend', 'img-src', $image, 1700000010)]),
                $ajax(['action' => 'deleteReports']),
                $ajax([], [], 'GET'),
            ]];
        }
        yield 'without a token' => [[
            ...$start('admin'),
            ['POST', $https . $control, ['body' => ['action' => 'deleteReports'], 'sql' => [self::report(1, 'backend', 'img-src', $image, 1700000010)]]],
            ['POST', $https . $control . '?token=' . str_repeat('0', 64), ['body' => ['action' => 'deleteReports']]],
        ]];
        yield 'without a login' => [[
            ['POST', $https . $control, ['body' => ['action' => 'deleteReports']]],
        ]];
    }
}
