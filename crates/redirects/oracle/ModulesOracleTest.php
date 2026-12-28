<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Redirects;

use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/RedirectsRecording.php';

/**
 * Records the modules for redirects, QR codes and short URLs with their filters for users with different rights, and
 * the check of short URLs.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/redirects/oracle/ModulesOracleTest.php
 */
final class ModulesOracleTest extends RedirectsRecording
{
    protected const FIXTURE = '../../../redirects/tests/fixtures/modules.json';

    private const MODULE = '/typo3/module/link-management/';

    protected function setUp(): void
    {
        $this->testExtensionsToLoad[] = 'crates/redirects/oracle/Extensions/rust_oracle_redirects';
        parent::setUp();
        if ($this->dataName() === 'user modules only') {
            // The access to the modules without the right to see redirects
            $groups = $this->get(ConnectionPool::class)->getConnectionForTable('be_groups');
            $groups->update('be_groups', ['tables_select' => 'pages,tt_content', 'tables_modify' => 'pages,tt_content'], ['uid' => 20]);
        }
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_redirect');
        $count = match ($this->dataName()) {
            'pages of the list', 'pages of an editor' => 120,
            'none' => -1,
            default => 0,
        };
        if ($count < 0) {
            $connection->truncate('sys_redirect');
        }
        // Different paths and hits, as the order of equal values is up to the database
        for ($number = 1; $number <= $count; $number++) {
            $connection->insert('sys_redirect', [
                'pid' => 0, 'createdon' => 1700001000 + $number, 'updatedon' => 1700001000, 'createdby' => 20, 'source_host' => 'second.example', 'source_path' => sprintf('/n/%03d', $number),
                'target' => 't3://page?uid=' . ($number % 3 === 0 ? 103 : 102), 'target_statuscode' => 307, 'hitcount' => 100 + $number, 'lasthiton' => 1700002000 + $number, 'redirect_type' => 'default', 'integrity_status' => 'no_conflict', 'creation_type' => 1,
            ]);
        }
    }

    private static function module(string $query = '', string $module = 'redirects', ?array $body = null): array
    {
        return self::request(self::MODULE . $module, $query, $body);
    }

    public static function scenarios(): \Generator
    {
        $all = [self::module(), self::module('', 'qrcodes'), self::module('', 'short-urls'), self::module('demand%5Bsource_path%5D=old'), self::module('demand%5Bsource_path%5D=AbC', 'short-urls'), self::module('demand%5Bsource_path%5D=none', 'qrcodes')];
        foreach (['admin', 'redirects', 'reader', 'below', 'language', 'pages'] as $user) {
            yield 'user ' . $user => [self::timed(self::login($user), $all)];
        }
        yield 'user modules only' => [self::timed(self::login('redirects'), $all)];
        $filter = static fn(array $demand, string $module = 'redirects'): array => self::module(http_build_query(['demand' => $demand]), $module);
        foreach (['admin', 'redirects'] as $user) {
            yield 'filter ' . $user => [self::timed(self::login($user), [
                $filter(['source_host' => 'second.example']), $filter(['source_host' => '*']), $filter(['source_host' => '0']), $filter(['source_host' => "x' OR 1=1 -- "]),
                $filter(['source_path' => '%']), $filter(['source_path' => '_']), $filter(['source_path' => '"><script>alert(1)</script>']), $filter(['source_path' => 'E']),
                $filter(['target' => 'page']), $filter(['target' => 'uid=102']), $filter(['target' => '\\']),
                $filter(['target_statuscode' => '301']), $filter(['target_statuscode' => '-1']), $filter(['target_statuscode' => 'abc']),
                $filter(['max_hits' => '1']), $filter(['max_hits' => '-1']), $filter(['max_hits' => '6']),
                $filter(['creation_type' => '0']), $filter(['creation_type' => '1']), $filter(['creation_type' => '-1']), $filter(['creation_type' => '']),
                $filter(['protected' => '1']), $filter(['protected' => '0']), $filter(['protected' => '-1']),
                $filter(['integrity_status' => 'no_conflict']), $filter(['integrity_status' => 'shadowed']), $filter(['integrity_status' => '']),
                $filter(['createdby' => '1']), $filter(['createdby' => '0']), $filter(['createdby' => '-2']), $filter(['createdby' => '-1']), $filter(['createdby' => '20', 'target' => '102', 'protected' => '0']),
                $filter(['redirect_type' => 'short_url']), $filter(['unknown' => 'x']), self::module('demand=text'), self::module('demand%5Bsource_path%5D%5B%5D=x'), self::module('demand%5Bsource_host%5D%5B%5D=x'),
                self::module('', 'redirects', ['demand' => ['source_path' => 'old'], 'orderField' => 'source_path']),
                self::module('demand%5Bsource_path%5D=file', 'redirects', ['demand' => ['source_path' => 'old']]),
                self::module('listener=1'), self::module('listener=1&demand%5Bcreatedby%5D=20'),
            ])];
        }
        $order = [];
        foreach (['source_path', 'createdon', 'uid', 'target; DROP TABLE pages', ''] as $field) {
            foreach (['asc', 'desc', 'DESC'] as $direction) {
                // Fields with equal values are left out, whose order is up to the database
                $order[] = self::module(http_build_query(['orderField' => $field, 'orderDirection' => $direction, 'demand' => $field === 'source_path' ? [] : ['source_path' => 'old']]));
            }
        }
        yield 'order' => [self::timed(self::login('admin'), $order, [self::module('orderField%5B%5D=x'), self::module('orderDirection%5B%5D=x')])];
        $pages = [self::module('orderField=source_path')];
        foreach (['0', '1', '2', '3', '4', '-1', 'x', '99999'] as $page) {
            $pages[] = self::module('orderField=source_path&page=' . $page);
        }
        foreach (['hitcount', 'lasthiton', 'createdon'] as $field) {
            $pages[] = self::module('orderField=' . $field . '&orderDirection=desc&page=2&demand%5Bsource_path%5D=%2Fn%2F');
        }
        yield 'pages of the list' => [self::timed(self::login('admin'), $pages)];
        yield 'pages of an editor' => [self::timed(self::login('redirects'), $pages)];
        yield 'none' => [self::timed(self::login('admin'), $all)];
        yield 'without counting' => [self::timed(self::login('admin'), $all), [], ['SYS' => ['features' => ['redirects.hitCount' => false]]]];
        yield 'type of the module' => [self::timed(self::login('admin'), [
            self::module('redirectType=short_url'), self::module(), self::module('', 'redirects', ['redirectType' => 'qrcode']), self::module('redirectType=', 'qrcodes'), self::module('', 'short-urls'),
        ])];
        $validate = static fn(array $body): array => self::request('/typo3/ajax/short-url/validate', '', $body);
        $checks = [];
        foreach (['/AbCdEfGh', 'AbCdEfGh', '/abcdefgh', '/new', '', '0', '//AbCdEfGh', '/deleted', '/disabled', '/foreign-host', "/x'\"<script>"] as $path) {
            $checks[] = $validate(['source_host' => $path === '/foreign-host' ? 'third.example' : 'second.example', 'source_path' => $path]);
        }
        foreach (['admin', 'pages'] as $user) {
            yield 'short URLs of ' . $user => [self::timed(self::login($user), $checks, [
                $validate(['source_path' => '/AbCdEfGh']), $validate(['source_host' => 'second.example']), $validate(['x' => 'y']), $validate(['source_host' => '', 'source_path' => '/without-host']),
            ])];
        }
    }

    protected static function verify(\stdClass $scenarios): void
    {
        $body = static fn(string $scenario, int $step): string => $scenarios->{$scenario}->steps[$step + 4]->response->body;
        self::achieved(str_contains($body('user admin', 0), '/foreign-host') && !str_contains($body('user redirects', 0), '/foreign-host'), 'redirects of other hosts are only for administrators');
        self::achieved(!str_contains($body('user modules only', 0), '/old') && str_contains($body('user modules only', 0), 'Access denied'), 'the module without the right to see redirects');
        self::achieved(str_contains($body('user redirects', 0), '/old') && !str_contains($body('user redirects', 0), '/to-internal') && !str_contains($body('user redirects', 0), '/secret-file'), 'targets without access are left out');
        self::achieved(str_contains($body('user redirects', 2), '/AbCdEfGh') && str_contains($body('user redirects', 1), '/_redirect/'), 'short URLs and QR codes');
        self::achieved(str_contains($body('pages of an editor', 2), '/n/0') && str_contains($body('pages of the list', 4), '/n/1'), 'pages');
        self::achieved(str_contains($body('filter admin', 39), 'listener.example'), 'a listener changes the module');
        self::achieved(str_contains($body('short URLs of admin', 0), 'false') && str_contains($body('short URLs of admin', 3), 'true'), 'short URLs are checked');
    }
}
