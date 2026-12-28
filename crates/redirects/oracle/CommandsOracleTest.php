<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Redirects;

use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/RedirectsRecording.php';
require_once __DIR__ . '/Extensions/rust_oracle_redirects/Classes/Listeners.php';
require_once __DIR__ . '/Extensions/rust_oracle_redirects/Classes/CommandController.php';

/**
 * Records `redirects:checkintegrity` and `redirects:cleanup` with their options: what they write to the output and to
 * the database.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/redirects/oracle/CommandsOracleTest.php
 */
final class CommandsOracleTest extends RedirectsRecording
{
    protected const FIXTURE = '../../../redirects/tests/fixtures/commands.json';

    protected function setUp(): void
    {
        $this->testExtensionsToLoad[] = 'crates/redirects/oracle/Extensions/rust_oracle_redirects';
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_redirect');
        $day = 86400;
        $rows = str_starts_with($this->dataName(), 'check') ? [
            // Addresses of pages in both languages, below the start page and at the start page itself
            ['source_path' => '/about/team/lead'], ['source_path' => '/about/'], ['source_host' => 'zweite.example', 'source_path' => '/ueber-uns/mannschaft'],
            ['source_host' => '*', 'source_path' => '/foreign'], ['source_host' => 'third.example', 'source_path' => '/'], ['source_path' => '/hidden'],
            ['source_path' => '#^/about/int.*#', 'is_regexp' => 1], ['source_path' => '/elsewhere', 'disabled' => 1],
            // The second one never applies
            ['source_path' => '/twice', 'target' => 'https://first.example/'], ['source_path' => '/twice/', 'target' => 'https://second.example/<b>'],
            ['source_path' => '/listener/status'], ['source_path' => '/listener/known'], ['source_path' => '/listener/none', 'integrity_status' => 'shadowed'],
            // Without a conflict any longer
            ['source_path' => '/was-shadowed', 'integrity_status' => 'shadowed'], ['source_path' => '/was-a-page', 'integrity_status' => 'self_reference'], ['source_path' => '/deleted-conflict', 'integrity_status' => 'shadowed', 'deleted' => 1],
        ] : [
            ['source_path' => '/old/1', 'createdon' => time() - 91 * $day, 'hitcount' => 0], ['source_path' => '/old/2', 'createdon' => time() - 91 * $day, 'hitcount' => 5], ['source_path' => '/old/3', 'createdon' => time() - 89 * $day],
            ['source_path' => '/protected', 'protected' => 1], ['source_path' => '/by-hand', 'creation_type' => 1], ['source_path' => '/imported', 'creation_type' => 2],
            ['source_path' => '/found', 'target_statuscode' => 302], ['source_path' => '/shadowed', 'integrity_status' => 'shadowed'], ['source_host' => '*', 'source_path' => '/any'], ['source_host' => 'third.example', 'source_path' => '/third'], ['source_host' => '', 'source_path' => '/none'],
            ['source_path' => '/qr', 'redirect_type' => 'qrcode'], ['source_path' => '/short', 'redirect_type' => 'short_url'], ['source_path' => '/disabled-one', 'disabled' => 1], ['source_path' => '/deleted-one', 'deleted' => 1],
            ['source_path' => '/recent', 'createdon' => time() - 2 * $day], ['source_path' => '/ABC', 'createdon' => time() - 3 * $day],
        ];
        foreach ($rows as $row) {
            $connection->insert('sys_redirect', $row + ['pid' => 0, 'createdon' => 1700000000, 'updatedon' => 1700000000, 'source_host' => 'second.example', 'target' => 't3://page?uid=102', 'target_statuscode' => 307, 'creation_type' => 0, 'redirect_type' => 'default', 'integrity_status' => 'no_conflict']);
        }
    }

    private static function console(string $command, string ...$tokens): array
    {
        return self::request('/typo3/ajax/rust-oracle/command', '', ['command' => 'redirects:' . $command, 'tokens' => $tokens]);
    }

    public static function scenarios(): \Generator
    {
        $sql = static function (string $statement, array $step): array {
            $step[2]['sql'] = [$statement];
            return $step;
        };
        yield 'check all' => [self::timed(self::login('admin'), [
            self::console('checkintegrity'), self::console('checkintegrity'),
            $sql('DELETE FROM sys_redirect WHERE uid > 11', self::console('checkintegrity')),
            // Addresses of pages are compared with the cached redirects
            $sql('DELETE FROM sys_redirect', self::console('checkintegrity')), self::commit(['cacheCmd' => 'pages']), self::console('checkintegrity'),
        ])];
        yield 'check a site' => [self::timed(self::login('admin'), [
            self::console('checkintegrity', 'third'), self::console('checkintegrity', 'second'), self::console('checkintegrity', ''), self::console('checkintegrity', '0'), self::console('checkintegrity', 'missing'), self::console('checkintegrity', 'second', 'more'),
        ])];
        foreach ([
            'nothing given' => [], 'days' => ['--days', '1'], 'days short' => ['-a', '1'], 'days zero' => ['--days=0'], 'days without value' => ['--days'], 'days in the future' => ['--days=-1'], 'days signed' => ['--days=+80'],
            'hits' => ['--hitCount=1', '--days=1'], 'hits negative' => ['--hitCount=-1', '--days=1'], 'domain' => ['--domain=third.example'], 'domains' => ['-d', '*', '-d', 'third.example', '--days=1'], 'domain without value' => ['--domain'], 'domain hostile' => ["--domain=x' OR 1=1 -- "],
            'status codes' => ['-s', '302', '-s', '301'], 'status code text' => ['--statusCode=abc'], 'status code without value' => ['-s'],
            'path' => ['--path=/old/%', '--days=1'], 'path exact' => ['--path=/old/1'], 'path case' => ['--path=/abc', '--days=1'], 'path underscore' => ['-p', '/old/_', '-a1'],
            'creation type' => ['--creationType=1'], 'creation types all' => ['--creationType=-1'], 'creation type short' => ['-t', '2'], 'integrity' => ['--integrityStatus=shadowed'], 'redirect type' => ['--redirectType=short_url'], 'everything' => ['--creationType=-1', '--days=-1'],
            'unknown option' => ['--unknown'],
        ] as $name => $tokens) {
            yield 'clean ' . $name => [self::timed(self::login('admin'), [self::console('cleanup', ...$tokens)])];
        }
    }

    protected static function verify(\stdClass $scenarios): void
    {
        $answer = static fn(string $scenario, int $step): \stdClass => json_decode($scenarios->{$scenario}->steps[$step + 4]->response->body);
        self::achieved(substr_count($answer('check all', 0)->output, "\n") > 12 && $answer('check all', 5)->output === '', 'conflicts, and none without redirects');
        self::achieved(str_contains($answer('check all', 0)->output, 'found_by_listener'), 'a status of a listener');
        self::achieved(isset($answer('check a site', 4)->exception), 'an unknown site is refused');
        $left = static fn(string $name): array => array_column(end($scenarios->{'clean ' . $name}->steps)->database->sys_redirect, 'source_path');
        self::achieved(!in_array('/old/1', $left('nothing given'), true) && in_array('/old/3', $left('nothing given'), true) && in_array('/protected', $left('everything'), true), 'only old redirects that are not protected are removed');
        self::achieved(!in_array('/short', $left('nothing given'), true), 'the type has no effect');
        self::achieved(count($left('domain without value')) > count($left('nothing given')), 'an empty domain removes nothing');
    }
}
