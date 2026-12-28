<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Redirects;

use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\RustOracle\Backend\BackendModulesOracleTest;
use TYPO3\TestingFramework\Core\Testbase;

require_once __DIR__ . '/RedirectsRecording.php';
require_once __DIR__ . '/Extensions/rust_oracle_redirects/Classes/Listeners.php';

/**
 * Records requests of visitors that a redirect answers or does not answer: hosts, paths, queries, regular expressions
 * with what a visitor may put into their captures, targets of all link types, loops, hits and listeners.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/redirects/oracle/FrontendOracleTest.php
 */
final class FrontendOracleTest extends RedirectsRecording
{
    protected const FIXTURE = '../../../redirects/tests/fixtures/frontend.json';

    protected const SITES = [
        'modules' => [
            'rootPageId' => 1,
            'base' => 'https://localhost/',
            'languages' => [
                ['title' => 'English', 'enabled' => true, 'languageId' => 0, 'base' => '/', 'locale' => 'en_US.UTF-8', 'navigationTitle' => 'English', 'flag' => 'us'],
            ],
        ],
        'paths' => [
            'rootPageId' => 300,
            'base' => 'https://paths.example/',
            'languages' => [
                ['title' => 'English', 'enabled' => true, 'languageId' => 0, 'base' => '/en/', 'locale' => 'en_US.UTF-8', 'navigationTitle' => 'English', 'flag' => 'us'],
                ['title' => 'Deutsch', 'enabled' => true, 'languageId' => 1, 'base' => '/de/', 'locale' => 'de_DE.UTF-8', 'navigationTitle' => 'Deutsch', 'flag' => 'de', 'fallbackType' => 'strict', 'fallbacks' => ''],
            ],
        ],
    ] + parent::SITES;

    private const TARGETS = [
        'page' => 't3://page?uid=101', 'page-hidden' => 't3://page?uid=104', 'page-deleted' => 't3://page?uid=105', 'page-members' => 't3://page?uid=106', 'page-internal' => 't3://page?uid=103',
        'page-folder' => 't3://page?uid=108', 'page-foreign' => 't3://page?uid=201', 'page-without-site' => 't3://page?uid=310', 'page-missing' => 't3://page?uid=9999', 'page-current' => 't3://page?uid=current',
        'page-without-uid' => 't3://page', 'page-german' => 't3://page?uid=101&_language=1', 'page-untranslated' => 't3://page?uid=106&_language=1', 'page-other-language' => 't3://page?uid=101&_language=7',
        'page-fragment' => 't3://page?uid=101#c5', 'page-fragment-number' => 't3://page?uid=101#5', 'page-type' => 't3://page?uid=101&type=98', 'page-parameters' => 't3://page?uid=101&a=1&b[c]=2',
        'page-additional' => 't3://page?uid=101 - - - &tx_x[y]=1&z=%26', 'page-target' => 't3://page?uid=101 _blank class "A title"', 'page-paths' => 't3://page?uid=300', 'page-plain' => '101', 'page-plain-type' => '101,98',
        'file' => 't3://file?uid=1', 'file-missing' => 't3://file?uid=99', 'file-identifier' => 't3://file?identifier=1:/public/document.txt', 'file-parameters' => 't3://file?uid=1 - - - &v=1', 'folder' => 't3://folder?storage=1&identifier=/public/',
        'folder-missing' => 't3://folder?storage=1&identifier=/nothing/', 'file-plain' => 'fileadmin/public/document.txt',
        'record' => 't3://record?identifier=item&uid=1', 'record-hidden' => 't3://record?identifier=item&uid=2', 'record-deleted' => 't3://record?identifier=item&uid=3', 'record-foreign' => 't3://record?identifier=item&uid=4',
        'record-outside' => 't3://record?identifier=item&uid=5', 'record-unknown' => 't3://record?identifier=other&uid=1', 'record-only-third' => 't3://record?identifier=third&uid=5',
        'url' => 'https://example.com/x', 'url-http' => 'http://example.com/x', 'url-query' => 'https://example.com/x?a=own&b=2#part', 'url-user' => 'https://user:secret@example.com/', 'url-port' => 'https://example.com:8443/x',
        'url-without-scheme' => 'example.com/x', 'url-relative-scheme' => '//example.com/x', 'relative' => '/target', 'relative-query' => '/target?a=own&b=2#part', 'relative-parameters' => '/target - - - &a=added&c=3',
        'url-umlaut' => 'https://example.com/über uns', 'url-ftp' => 'ftp://example.com/x', 'relative-colon' => '/a:b', 'word' => 'word',
        'email' => 'mailto:a@example.com', 'telephone' => 'tel:+4912345', 'script' => 'javascript:alert(1)', 'data' => 'data:text/html,x', 'unknown' => 't3://unknown?uid=1', 'empty' => '',
    ];

    /** Regular expressions with what follows the first part of the path. */
    private const EXPRESSIONS = [
        'slash' => ['(.*)', '/$1'],
        'absolute' => ['(.*)', 'https://example.com/$1'],
        'glued' => ['(.*)', 'https://example.com$1'],
        'host' => ['(.*)', 'https://$1.example.com/'],
        'whole' => ['(.*)', '$1'],
        'query' => ['(.*)', '/target?value=$1'],
        'fragment' => ['(.*)', '/target#$1'],
    ];

    protected function setUp(): void
    {
        $this->testExtensionsToLoad[] = 'crates/redirects/oracle/Extensions/rust_oracle_redirects';
        parent::setUp();
        $pool = $this->get(ConnectionPool::class);
        $insert = static fn(string $table, array $row): int => $pool->getConnectionForTable($table)->insert($table, $row);
        foreach ([101 => 'Item', 102 => 'Page', 103 => 'Third', 300 => 'Paths'] as $uid => $title) {
            $page = [101 => 100, 102 => 200, 103 => 1, 300 => 300][$uid];
            $insert('sys_template', [
                'uid' => $uid, 'pid' => $page, 'title' => $title, 'root' => 1, 'clear' => 3,
                'config' => "page = PAGE\npage.10 = TEXT\npage.10.value = Page of $title\nconfig.recordLinks.item {\n  typolink.parameter = 102\n  typolink.additionalParams = &item={field:uid}\n  typolink.additionalParams.insertData = 1\n}\nconfig.recordLinks.third < config.recordLinks.item\n",
            ]);
        }
        $pool->getConnectionForTable('sys_template')->delete('sys_template', ['uid' => 1]);
        $handler = static fn(string $name): string => "TCEMAIN.linkHandler.$name {\n  handler = TYPO3\\CMS\\Backend\\LinkHandler\\RecordLinkHandler\n  configuration.table = tx_rustoracleredirects_item\n}\n";
        $pool->getConnectionForTable('pages')->update('pages', ['TSconfig' => $handler('item')], ['uid' => 100]);
        $pool->getConnectionForTable('pages')->update('pages', ['TSconfig' => $handler('item') . $handler('third')], ['uid' => 200]);
        $insert('pages', ['uid' => 310, 'pid' => 0, 'title' => 'Outside', 'slug' => '/outside', 'doktype' => 1, 'sorting' => 2048, 'perms_everybody' => 27]);
        foreach ([[1, 102, 0, 0], [2, 102, 1, 0], [3, 102, 0, 1], [4, 201, 0, 0], [5, 0, 0, 0]] as [$uid, $page, $hidden, $deleted]) {
            $insert('tx_rustoracleredirects_item', ['uid' => $uid, 'pid' => $page, 'title' => 'Item ' . $uid, 'hidden' => $hidden, 'deleted' => $deleted]);
        }
        $uid = 100;
        $redirect = static function (string $path, string $target, array $fields = []) use (&$uid, $insert): void {
            $insert('sys_redirect', $fields + [
                'uid' => ++$uid, 'pid' => 0, 'source_host' => '*', 'source_path' => $path, 'target' => $target, 'target_statuscode' => 307, 'createdon' => 1700000000, 'updatedon' => 1700000000, 'redirect_type' => 'default',
            ]);
        };
        foreach (self::TARGETS as $name => $target) {
            $redirect('/to/' . $name, $target);
            $redirect('/kept/' . $name, $target, ['keep_query_parameters' => 1, 'force_https' => 1, 'target_statuscode' => 301]);
        }
        foreach (self::EXPRESSIONS as $name => [$expression, $target]) {
            $redirect('#^/re/' . $name . $expression . '#', $target, ['is_regexp' => 1]);
            $redirect('#^/requ/' . $name . $expression . '#', $target, ['is_regexp' => 1, 'respect_query_parameters' => 1]);
        }
        foreach ([
            ['/star', 'https://star.example/'],
            ['/star', 'https://host.example/', ['source_host' => 'second.example']],
            ['/star', 'https://port.example/', ['source_host' => 'second.example:8080']],
            ['/upper', 'https://upper.example/', ['source_host' => 'SECOND.example']],
            ['/empty-host', 'https://empty.example/', ['source_host' => '']],
            ['/', 'https://root.example/', ['source_host' => 'third.example']],
            ['/', 'https://start.example/', ['source_host' => 'paths.example']],
            ['/slashes///', 'https://slashes.example/'],
            ['noslash', 'https://noslash.example/'],
            ['/café', 'https://cafe.example/'],
            ['/with space', 'https://space.example/'],
            ['/plus+', 'https://plus.example/'],
            ['/encoded%20path', 'https://encoded.example/'],
            ['/Case', 'https://case.example/'],
            ['/about', 'https://covers-a-page.example/', ['source_host' => 'second.example']],
            ['/q?a=1', 'https://query.example/1', ['respect_query_parameters' => 1]],
            ['/q/?a=2', 'https://query.example/2', ['respect_query_parameters' => 1]],
            ['/q?a=3', 'https://query.example/3', ['respect_query_parameters' => 1]],
            ['/q/?a=3', 'https://query.example/3-slash', ['respect_query_parameters' => 1]],
            ['/q?a=1&b=2', 'https://query.example/both', ['respect_query_parameters' => 1]],
            ['/q', 'https://query.example/flat'],
            ['/only', 'https://query.example/only', ['respect_query_parameters' => 1]],
            ['/brackets?tx[a]=1&tx[b]=2', 'https://query.example/brackets', ['respect_query_parameters' => 1]],
            ['/encoded?tx%5Ba%5D=1', 'https://query.example/encoded', ['respect_query_parameters' => 1]],
            ['/inactive?a=1', 'https://query.example/inactive', ['respect_query_parameters' => 1, 'starttime' => 4102444800]],
            ['/inactive/?a=1', 'https://query.example/never', ['respect_query_parameters' => 1]],
            ['/later', 'https://time.example/later', ['starttime' => 4102444800]],
            ['/over', 'https://time.example/over', ['endtime' => 1700000000]],
            ['/now', 'https://time.example/now', ['starttime' => 1700000000, 'endtime' => 4102444800]],
            ['/second-choice', 'https://time.example/first', ['endtime' => 1700000000]],
            ['/second-choice', 'https://time.example/second'],
            ['/second-choice', 'https://time.example/third'],
            ['/hidden', 'https://time.example/hidden', ['disabled' => 1]],
            ['/removed', 'https://time.example/removed', ['deleted' => 1]],
            ['#^/order#', 'https://order.example/expression', ['is_regexp' => 1]],
            ['/order', 'https://order.example/flat'],
            ['#^/order\?x=1$#', 'https://order.example/expression-with-query', ['is_regexp' => 1, 'respect_query_parameters' => 1]],
            ['/order?x=1', 'https://order.example/flat-with-query', ['respect_query_parameters' => 1]],
            ['#^/order/more#', 'https://order.example/more', ['is_regexp' => 1]],
            ['#^/order/last#', 'https://order.example/last', ['is_regexp' => 1, 'respect_query_parameters' => 1]],
            ['#^/order/last#', 'https://order.example/last-flat', ['is_regexp' => 1]],
            ['#^/end$#', 'https://order.example/end', ['is_regexp' => 1]],
            ['#^/invalid(#', 'https://invalid.example/', ['is_regexp' => 1]],
            ['/without-delimiters/', 'https://delimiters.example/', ['is_regexp' => 1]],
            ['#^/slow/(a+)+$#', 'https://slow.example/', ['is_regexp' => 1]],
            ['#^/slower/(?:.*?b)*?(?:.*?c)*?(?:.*?d)*?z$#', 'https://slower.example/', ['is_regexp' => 1]],
            ['#^/deep/(?:(a)|b)*$#', 'https://deep.example/', ['is_regexp' => 1]],
            ['#^/named/(?<year>\d+)-(?<slug>[a-z]+)#', '/blog/$year/$slug/$1$2', ['is_regexp' => 1]],
            ['#^/many/(.)(.)(.)(.)(.)(.)(.)(.)(.)(.)(.)$#', '/$1-$2-$11-$10-$0', ['is_regexp' => 1]],
            ['#^/optional(/a)?(/b)?$#', '/x$1y$2z', ['is_regexp' => 1]],
            ['#^/ümlaut/(.)#u', '/$1', ['is_regexp' => 1]],
            ['#^/ignore-case$#i', '/ignored', ['is_regexp' => 1]],
            ['#^/capture-page/(\d+)$#', 't3://page?uid=$1', ['is_regexp' => 1]],
            ['#^/kept-capture/(.*)$#', 'https://example.com/$1?own=1', ['is_regexp' => 1, 'keep_query_parameters' => 1]],
            ['/not-a-regexp/(.*)', '/$1'],
            ['/self', '/self'],
            ['/self-host', 'https://second.example/self-host', ['source_host' => 'second.example']],
            ['/self-scheme', 'http://second.example/self-scheme'],
            ['/self-query', '/self-query?b=2&a=1'],
            ['/self-fragment', '/self-fragment#part'],
            ['/self-user', 'https://user@second.example/self-user'],
            ['/self-port', 'https://second.example:443/self-port'],
            ['/self-slash', '/self-slash/'],
            ['/about/team', 't3://page?uid=102'],
            ['/self-kept', '/self-kept', ['keep_query_parameters' => 1]],
            ['/301', '/s', ['target_statuscode' => 301]],
            ['/302', '/s', ['target_statuscode' => 302]],
            ['/303', '/s', ['target_statuscode' => 303]],
            ['/308', '/s', ['target_statuscode' => 308]],
            ['/count', '/counted', ['hitcount' => 41]],
            ['/no-count', '/counted', ['hitcount' => 41, 'disable_hitcount' => 1]],
            ['/listener/response', 'https://example.com/'],
            ['/listener/empty', 'https://example.com/empty'],
        ] as $arguments) {
            $redirect(...$arguments);
        }
        foreach (['pages', 'sys_redirect', 'sys_template', 'tx_rustoracleredirects_item'] as $table) {
            Testbase::resetTableSequences($pool->getConnectionForTable($table), $table);
        }
    }

    protected function observedTables(): array
    {
        $tables = BackendModulesOracleTest::observedTables();
        // The other recordings would only grow
        if (in_array($this->dataName(), ['hosts', 'hits', 'hits switched off', 'listeners', 'loops', 'status codes', 'methods', 'kept in the cache'], true)) {
            $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
            $tables['sys_redirect'] = $connection->executeQuery('SELECT uid, hitcount, lasthiton FROM sys_redirect ORDER BY uid')->fetchAllAssociative();
        }
        return $tables;
    }

    private static function visit(string $address, array $options = [], string $method = 'GET'): array
    {
        return [$method, str_starts_with($address, 'http') ? $address : 'https://second.example' . $address, $options];
    }

    public static function scenarios(): \Generator
    {
        $get = self::visit(...);
        yield 'hosts' => [array_map($get, [
            ...array_map(static fn(string $host): string => $host . '/star', ['https://second.example', 'http://second.example', 'https://second.example:8080', 'http://second.example:8080', 'https://second.example:443', 'https://SECOND.example', 'https://third.example', 'https://unknown.example', 'https://zweite.example', 'https://localhost', 'https://127.0.0.1', 'https://[::1]']),
            '/upper', 'https://SECOND.example/upper', '/empty-host', 'https://unknown.example/empty-host', 'https://third.example/', 'https://third.example', 'https://paths.example/', 'https://paths.example/en/', 'https://paths.example/en/star', 'https://paths.example/star', '/', 'https://unknown.example/',
        ])];
        yield 'paths' => [array_map($get, [
            '/slashes', '/slashes/', '/slashes//', '/slashes////', '/noslash', '/caf%C3%A9', '/caf%c3%a9/', '/cafe', '/with%20space', '/with+space', '/plus+', '/plus%2B', '/encoded%20path', '/encoded%2520path', '/case', '/Case', '/%43ase', '/about', '/about/', '/star/more', '//star', '/star%00', '/star%2F', '/%2Fstar', '/./star', '/star?', '/star?x=1', '/star#x', '/not-a-regexp/x', '/not-a-regexp/(.*)', '/nothing',
        ])];
        yield 'queries' => [array_map($get, [
            '/q', '/q?a=1', '/q/?a=1', '/q?a=2', '/q/?a=2', '/q?a=3', '/q/?a=3', '/q?a=1&b=2', '/q?b=2&a=1', '/q?a=1&c=3', '/q?0', '/q?a', '/q??a=1', '/only', '/only?a=1', '/only?', '/brackets?tx%5Ba%5D=1&tx%5Bb%5D=2', '/brackets?tx%5ba%5d=1&tx%5bb%5d=2', '/brackets?tx[a]=1&tx[b]=2', '/brackets?tx[a]=1', '/encoded?tx%5Ba%5D=1', '/encoded?tx[a]=1', '/inactive?a=1', '/inactive/?a=1',
        ])];
        yield 'times' => [array_map($get, ['/later', '/over', '/now', '/second-choice', '/hidden', '/removed'])];
        yield 'order' => [array_map($get, ['/order', '/order?x=1', '/order?x=2', '/order/more', '/order/more?x=1', '/order/last', '/order/last?x=1', '/end', '/end?x=1', '/end/', '/end%0A'])];
        yield 'expressions' => [array_map($get, [
            '/invalid', '/without-delimiters', '/xwithout-delimitersx', '/slow/aaaa', '/slow/' . str_repeat('a', 40) . '!', '/slower/' . str_repeat('bcd', 60), '/deep/' . str_repeat('ab', 1000), '/deep/' . str_repeat('ab', 30000),
            '/named/2024-spring', '/many/abcdefghijk', '/optional', '/optional/a', '/optional/b', '/optional/a/b', '/%C3%BCmlaut/%C3%A4', '/%C3%BCmlaut/%FF', '/IGNORE-case', '/capture-page/101', '/kept-capture/x?a=1&own=2', '/kept-capture/x',
        ])];
        $hostile = [
            'value', '/value', '//evil.example', '///evil.example', '////evil.example', '%2F%2Fevil.example', '/%2Fevil.example', '%5C%5Cevil.example', '%5Cevil.example', '/%5Cevil.example', '%09//evil.example', '/%09/evil.example', '%0A//evil.example', '%20//evil.example',
            '%0D%0ASet-Cookie:%20a=b', '%0D%0A%0D%0A%3Cscript%3E', '%00', '%00//evil.example', '%7F', '%FF', '%C3%28', '%E2%80%AE', '@evil.example', ':80@evil.example', '.evil.example', ':99999', ':0', '%3A8080', '%3Fa=1', '%3Fa=1%3Fb=2', '%23fragment', '%2523', '%25', '%', '%2', '../../typo3/', '..%2F..%2Ftypo3', '%22%3E%3Cscript%3E', "'", 'a b', 'a+b', '$1', '%241', '$0', '\\', 'javascript:alert(1)', 'https://evil.example', 'https:%2F%2Fevil.example', 'evil.example%23', 'evil.example%3F', 'evil.example/', 'evil.example%5C', '[::1]', '%E3%80%82evil', 'xn--evil', '', '?a=1&b=2', 'x?a=//evil.example', 'x?%0D%0AX:%20y',
        ];
        foreach (array_keys(self::EXPRESSIONS) as $name) {
            yield 'captures ' . $name => [array_map(static fn(string $value): array => $get('/re/' . $name . $value), $hostile)];
        }
        yield 'captures with query' => [[
            ...array_map(static fn(string $value): array => $get('/requ/slash' . $value), $hostile),
            ...array_map(static fn(string $value): array => $get('/requ/query' . $value), ['x?a=1&b=2', 'x', '?a=1%26c=3', '%26admin=1', '%3D', 'x?a%5B%5D=1']),
        ]];
        foreach (['second' => 'https://second.example', 'german' => 'https://zweite.example', 'third' => 'http://third.example', 'unknown' => 'https://unknown.example'] as $name => $host) {
            yield 'targets ' . $name => [array_map(static fn(string $target): array => $get($host . '/to/' . $target), array_keys(self::TARGETS))];
        }
        yield 'targets kept' => [[
            ...array_map(static fn(string $target): array => $get('http://second.example/kept/' . $target . '?a=1&x[y]=2&e=&n=%20%26'), array_keys(self::TARGETS)),
            ...array_map($get, ['/kept/page', '/kept/url', '/kept/url?', '/kept/url?a', '/kept/url?a=1&a=2', '/kept/url?a[]=1&a[]=2', '/kept/url?a.b=1&c%20d=2', '/kept/url?%0D%0AX=1', '/kept/url?a=%0D%0AX', '/kept/url-query?a=theirs&b[]=x', '/kept/relative-parameters?a=theirs', '/kept/page?id=1&type=5', '/kept/page?cHash=abc', '/kept/page?L=1', '/to/page?a=1', '/to/url?a=1']),
        ]];
        yield 'loops' => [array_map($get, [
            '/self', '/self?a=1', '/self-host', 'https://third.example/self-host', '/self-scheme', 'http://second.example/self-scheme', '/self-query', '/self-query?a=1&b=2', '/self-query?b=2&a=1', '/self-query?a=1', '/self-fragment', '/self-user', '/self-port', '/self-slash', '/self-slash/', '/about/team', '/about/team?a=1', '/self-kept', '/self-kept?a=1',
        ])];
        yield 'status codes' => [array_map($get, ['/301', '/302', '/303', '/308'])];
        yield 'methods' => [[$get('/star', ['body' => ['a' => 'b']], 'POST'), $get('/star', [], 'HEAD'), $get('/star', [], 'OPTIONS'), $get('/star?eID=dumpFile'), $get('/typo3/star'), $get('/kept/url?a=1', ['body' => ['a' => 'b', 'c' => 'd']], 'POST')]];
        $hits = array_map($get, ['/count', '/count', '/no-count', '/count?a=1', '/self', '/listener/match', '/hidden']);
        yield 'hits' => [$hits];
        yield 'hits switched off' => [$hits, [], ['SYS' => ['features' => ['redirects.hitCount' => false]]]];
        yield 'listeners' => [array_map($get, ['/listener/match', '/listener/match?a=1&b=%20', 'https://unknown.example/listener/match', '/listener/any%20host?a=1', '/listener/any%20host', '/listener/empty', '/listener/response'])];
        yield 'kept in the cache' => [[
            $get('/star'), $get('/nothing'),
            $get('/star', ['sql' => ["UPDATE sys_redirect SET target = 'https://changed.example/' WHERE source_path = '/star'"]]),
            $get('/nothing', ['sql' => ["UPDATE sys_redirect SET source_path = '/nothing' WHERE source_path = '/star'"]]),
            $get('https://localhost/nothing'), $get('https://third.example/nothing'), $get('https://later.example/star'),
        ]];
        yield 'site without TypoScript' => [[$get('/to/page', ['sql' => ['DELETE FROM sys_template']]), $get('/to/url'), $get('https://unknown.example/to/page')]];
        yield 'root page not available' => [[
            $get('/to/page', ['sql' => ['UPDATE pages SET hidden = 1 WHERE uid = 100']]), $get('/to/url'), $get('https://unknown.example/to/page'), $get('https://unknown.example/to/page-foreign'),
            $get('/to/page', ['sql' => ["UPDATE pages SET hidden = 0, fe_group = '-2' WHERE uid = 100"]]),
            $get('/to/page', ['sql' => ["UPDATE pages SET fe_group = '', doktype = 254 WHERE uid = 100"]]),
            $get('/to/page', ['sql' => ['UPDATE pages SET doktype = 4, shortcut = 102 WHERE uid = 100']]),
        ]];
    }

    protected static function verify(\stdClass $scenarios): void
    {
        $redirects = 0;
        $exceptions = 0;
        $others = 0;
        foreach ($scenarios as $scenario) {
            foreach ($scenario->steps as $step) {
                match (true) {
                    isset($step->response->exception) => $exceptions++,
                    isset($step->response->headers->location) => $redirects++,
                    default => $others++,
                };
            }
        }
        self::achieved($redirects > 400 && $others > 100, 'redirects and requests without one: ' . $redirects . '/' . $others . '/' . $exceptions);
    }
}
