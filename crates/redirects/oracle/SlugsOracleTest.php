<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Redirects;

use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/RedirectsRecording.php';

/**
 * Records changed slugs of pages with subpages and translations: the redirects and slugs EXT:redirects writes for users
 * with different rights and site settings, what the browser is told, undoing it, and what visitors get afterwards.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/redirects/oracle/SlugsOracleTest.php
 */
final class SlugsOracleTest extends RedirectsRecording
{
    protected const FIXTURE = '../../../redirects/tests/fixtures/slugs.json';

    /** Settings of the site by scenario. */
    private const SETTINGS = [
        'settings no redirects' => ['redirects' => ['autoCreateRedirects' => false]],
        'settings no slugs' => ['redirects' => ['autoUpdateSlugs' => false]],
        'settings nothing' => ['redirects' => ['autoUpdateSlugs' => false, 'autoCreateRedirects' => false]],
        'settings limited' => ['redirects' => ['redirectTTL' => 30, 'httpStatusCode' => 301]],
    ];

    private const ENHANCERS = [
        'suffix' => ['type' => 'PageType', 'default' => '.html', 'index' => 'index', 'map' => ['feed.xml' => 13]],
    ];

    protected function setUp(): void
    {
        parent::setUp();
        $second = static::SITES['second'];
        $second['settings'] = self::SETTINGS[$this->dataName()] ?? [];
        if (str_contains($this->dataName(), 'suffix')) {
            $second['routeEnhancers'] = self::ENHANCERS;
        }
        if (str_contains($this->dataName(), 'limited suffix')) {
            $second['routeEnhancers']['suffix']['limitToPages'] = ['page["uid"] == 102', 101];
        }
        $this->writeSiteConfiguration('second', $second);
        $pool = $this->get(ConnectionPool::class);
        foreach ([100 => 'Second', 200 => 'Third'] as $page => $title) {
            $pool->getConnectionForTable('sys_template')->insert('sys_template', [
                'uid' => $page, 'pid' => $page, 'title' => $title, 'root' => 1, 'clear' => 3, 'config' => "page = PAGE\npage.10 = TEXT\npage.10.field = title",
            ]);
        }
        \TYPO3\TestingFramework\Core\Testbase::resetTableSequences($pool->getConnectionForTable('sys_template'), 'sys_template');
    }

    protected function observedTables(): array
    {
        $tables = parent::observedTables();
        // The site differs between the scenarios
        $directory = $this->instancePath . '/typo3conf/sites/';
        foreach (glob($directory . '*/config.yaml') as $file) {
            $tables['siteFiles'][substr($file, strlen($directory))] = file_get_contents($file);
        }
        ksort($tables['siteFiles']);
        return $tables;
    }

    private static function slug(int $page, string $slug, array $fields = []): array
    {
        return self::commit(['data' => ['pages' => [$page => ['slug' => $slug] + $fields]]]);
    }

    private static function visit(string $address): array
    {
        return ['GET', str_starts_with($address, 'http') ? $address : 'https://second.example' . $address];
    }

    /** Sends the ids of the notification in the latest module back, as the button in the browser does. */
    private static function revert(string ...$aspects): array
    {
        return self::request('/typo3/ajax/redirects/revert/correlation', '', ['correlation_ids' => array_map(
            static fn(string $aspect): string => str_contains($aspect, '$') || $aspect === '' ? $aspect : '{correlation:' . $aspect . '}',
            $aspects
        )]);
    }

    /** `{correlation:<aspect>}` is the latest id with the aspect in a page, `{correlation:page}` the one without any. */
    protected function resolvePlaceholders(mixed $value, array $bodies): mixed
    {
        if (is_string($value) && preg_match('/^\\{correlation:(\\w+)\\}$/', $value, $matches)) {
            $suffix = $matches[1] === 'page' ? '(?![\\/\\w])' : '\\/5d8e6e70\\/' . $matches[1];
            foreach (array_reverse($bodies) as $body) {
                if (preg_match_all('/0400\\$[A-Za-z0-9_-]+:[0-9a-f]{32}' . $suffix . '/', str_replace(['\\/', '&quot;'], ['/', '"'], $body), $found)) {
                    return end($found[0]);
                }
            }
            return '';
        }
        return parent::resolvePlaceholders($value, $bodies);
    }

    public static function scenarios(): \Generator
    {
        $module = self::request('/typo3/module/content/records', 'id=102');
        $visits = array_map(self::visit(...), ['/about', '/new', '/about/team', '/new/team', '/about/team/lead', '/ueber-uns', 'https://zweite.example/ueber-uns', 'https://zweite.example/ueber-uns/mannschaft', 'https://zweite.example/neu/mannschaft']);
        $about = [self::slug(101, '/new'), $module, $module, ...$visits];
        foreach (['admin', 'redirects', 'reader', 'below', 'language', 'pages'] as $user) {
            yield $user => [self::timed(self::login($user), $about, [
                self::slug(102, '/new/crew'),
                self::slug(121, '/neu'),
                self::slug(122, '/neu/leute'),
                $module,
                ...$visits,
            ])];
        }
        yield 'undo' => [self::timed(self::login('admin'), [
            self::slug(101, '/new'), $module, self::revert('redirect'), ...$visits,
            self::slug(101, '/newer'), $module, self::revert('page', 'slug', 'redirect'), ...$visits,
            self::slug(101, '/newest'), $module, self::revert('slug'), self::revert('page'), ...$visits,
            self::revert('redirect'), self::revert(), self::revert('unknown$'), self::revert(''), self::revert('0400$scope:subject/5d8e6e70/redirect'), self::revert("0400\$scope:subject/5d8e6e70/redirect\n"), self::revert('ffff$s:t/a/b'), self::revert('0401$subject'),
            self::request('/typo3/ajax/redirects/revert/correlation'),
            self::request('/typo3/ajax/redirects/revert/correlation', '', ['correlation_ids' => 'x']),
        ])];
        yield 'undo editor' => [self::timed(self::login('pages'), [self::slug(101, '/new'), $module, self::revert('page', 'slug', 'redirect'), ...$visits])];
        // In the same browser, so that the ids are known
        yield 'undo of another user' => [self::timed(self::login('admin'), [self::slug(101, '/new'), $module, self::request('/typo3/logout')], self::login('redirects'), [
            self::revert('page', 'slug', 'redirect'), ...$visits,
        ])];
        yield 'settings no redirects' => [self::timed(self::login('admin'), $about)];
        yield 'settings no slugs' => [self::timed(self::login('admin'), $about)];
        yield 'settings nothing' => [self::timed(self::login('admin'), $about)];
        yield 'settings limited' => [self::timed(self::login('admin'), $about)];
        $files = array_map(self::visit(...), ['/about', '/about.html', '/new.html', '/about/team.html', '/about/feed.xml', '/new/team.html', '/new/team']);
        yield 'suffix' => [self::timed(self::login('admin'), [self::slug(101, '/new'), $module, ...$files])];
        yield 'limited suffix' => [self::timed(self::login('admin'), [self::slug(101, '/new'), $module, ...$files])];
        yield 'special values' => [self::timed(self::login('admin'), [
            self::slug(101, '/about'),
            self::slug(101, ''),
            self::slug(101, '/'),
            self::slug(101, '/about/'),
            self::slug(101, 'no slash'),
            self::slug(101, '/Üm läut/ß'),
            self::slug(101, '/a', ['title' => 'With title', 'hidden' => '1']),
            self::slug(103, '/a/team'),
            self::slug(104, '/still-hidden'),
            self::slug(105, '/still-gone'),
            self::slug(108, '/a/box'),
            self::slug(100, '/root'),
            self::slug(100, '/'),
            self::slug(200, '/'),
            self::slug(201, '/abroad'),
            self::slug(300, '/no-site'),
            self::slug(9999, '/missing'),
            self::commit(['data' => ['pages' => ['101' => ['slug' => '/one'], '104' => ['slug' => '/two'], '201' => ['slug' => '/three']]]]),
            $module,
            self::commit(['data' => ['pages' => ['101' => ['title' => 'No slug']]]]),
            self::commit(['data' => ['pages' => ['NEW1' => ['pid' => '101', 'title' => 'New page', 'slug' => '/one/new-page']]]]),
            self::commit(['data' => ['pages' => ['102' => ['slug' => '/x'], '101' => ['slug' => '/y']]]]),
            $module,
        ])];
        yield 'similar names' => [self::timed(self::login('admin'), [
            self::commit(['data' => ['pages' => ['110' => ['slug' => '/about-more'], '102' => ['slug' => '/about/a/b']]]]),
            self::slug(101, '/short'),
            $module,
            self::slug(101, '/about-more'),
            self::slug(110, '/about-more/lead'),
            self::slug(102, '/about-more/lead'),
            $module,
        ])];
        yield 'history' => [self::timed(self::login('admin'), [
            self::slug(101, '/new'), $module,
            self::request('/typo3/record/history', 'element=pages%3A101'),
            self::request('/typo3/record/history', 'element=pages%3A101&rollbackFields=pages%3A101'),
            $module, ...$visits,
        ])];
        $flush = self::commit(['cacheCmd' => 'pages']);
        yield 'cache' => [self::timed(self::login('admin'), [
            self::visit('/old'), self::save('2', ['target' => 'https://changed.example/']), self::visit('/old'),
            self::save('2', ['source_path' => '/other']), self::visit('/old'), self::visit('/other'),
            self::save('2', ['source_host' => '*']), self::visit('/other'), self::visit('https://third.example/other'),
            self::save('2', ['disabled' => '1']), self::visit('/other'), self::save('2', ['disabled' => '0']), self::visit('/other'),
            self::save('NEW1', ['pid' => '0', 'source_host' => 'second.example', 'source_path' => '/created', 'target' => 'https://created.example/', 'redirect_type' => 'default']), self::visit('/created'),
            self::command('12', 'copy', '0'), self::command('12', 'delete'), self::visit('/created'),
            self::command('12', 'undelete'), self::visit('/created'), self::command('13', 'move', '100'), self::visit('/created'),
            self::commit(['cmd' => ['sys_redirect' => ['12' => ['delete' => '1'], '13' => ['delete' => '1']]]]), self::visit('/created'),
            ['GET', 'https://second.example/public-file', ['sql' => ["UPDATE sys_redirect SET source_path = '/moved' WHERE uid = 7"]]], self::visit('/moved'), $flush, self::visit('/public-file'), self::visit('/moved'),
            // A redirect that moves to another host applies there and no longer on the old one
            self::save('4', ['source_host' => 'third.example']), self::visit('/to-internal'), self::visit('https://third.example/to-internal'),
        ])];
    }

    protected static function verify(\stdClass $scenarios): void
    {
        $last = static fn(string $name): \stdClass => end($scenarios->{$name}->steps)->database;
        $redirects = static fn(string $name): int => count(array_filter($last($name)->sys_redirect, static fn(\stdClass $row): bool => $row->uid > 11 && !$row->deleted));
        $slugs = static fn(string $name): array => array_column($last($name)->pages, 'slug', 'uid');
        self::achieved($redirects('admin') > 6 && $slugs('admin')[107] === '/new/crew/lead', 'redirects and new slugs of subpages: ' . $redirects('admin'));
        self::achieved($slugs('undo editor')[102] === '/about/team' && $redirects('undo editor') === 0, 'an editor without rights for redirects can undo');
        self::achieved($slugs('undo of another user')[101] === '/new' && $redirects('undo of another user') > 0, 'another user cannot undo');
        self::achieved($redirects('settings no redirects') === 0 && $slugs('settings no redirects')[102] === '/new/team', 'only slugs');
        self::achieved($redirects('settings no slugs') === 1 && $slugs('settings no slugs')[102] === '/about/team', 'only the redirect of the page');
        $moved = array_map(static fn(\stdClass $step): int => $step->response->status, array_slice($scenarios->{'cache'}->steps, -2));
        self::achieved($moved === [404, 303], 'a redirect moves to another host: ' . implode(', ', $moved));
        self::achieved($redirects('settings nothing') === 0 && $slugs('settings nothing')[102] === '/about/team', 'nothing');
    }
}
