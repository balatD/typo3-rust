<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Redirects;

require_once __DIR__ . '/RedirectsRecording.php';

/**
 * Records what users with different rights write to `sys_redirect` through the DataHandler, with hostile values: the
 * guard for hosts and targets, short URLs, QR codes, the check of source hosts and shadowed redirects.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/redirects/oracle/HooksOracleTest.php
 */
final class HooksOracleTest extends RedirectsRecording
{
    protected const FIXTURE = '../../../redirects/tests/fixtures/hooks.json';

    public static function scenarios(): \Generator
    {
        $default = ['pid' => '0', 'source_host' => 'second.example', 'source_path' => '/new', 'target' => 't3://page?uid=102', 'redirect_type' => 'default'];
        $create = static fn(array $fields): array => self::save('NEW1', $fields + $default);
        $hosts = ['*', '', 'second.example', 'zweite.example', 'staging.second.example', 'zweite-staging.example', 'third.example', 'localhost', 'unknown.example', 'SECOND.example', 'second.example/path', 'https://second.example/x', '//third.example', ' second.example', '192.168.0.1', '[::1]', '::1', 'http://[2001:db8::1]:8080/', "second.example\n", 'a b'];
        $targets = [
            't3://page?uid=101', 't3://page?uid=103', 't3://page?uid=104', 't3://page?uid=105', 't3://page?uid=106', 't3://page?uid=201', 't3://page?uid=300', 't3://page?uid=9999', 't3://page?uid=current', 't3://page', 't3://page?uid=0', 't3://page?uid=-1',
            'T3://page?uid=103', ' t3://page?uid=103', 't3://page?uid=103 _blank', '"t3://page?uid=103"', 't3://page?uid=101&uid=103', 't3://page?alias=x', '103', '#103', 't3://page?uid=103#5',
            't3://file?uid=1', 't3://file?uid=2', 't3://file?uid=99', 't3://file?identifier=1:/secret/document.txt', 't3://file?identifier=1:/public/document.txt', 't3://folder?storage=1&identifier=/secret/', 't3://record?identifier=news&uid=1', 't3://unknown?uid=1', 't3://', 't3:///',
            'https://example.com/', '//evil.example', '/relative', 'mailto:a@example.com', 'javascript:alert(1)', '', 'fileadmin/secret/document.txt',
        ];
        $guard = [
            ...array_map(static fn(string $host): array => $create(['source_host' => $host, 'source_path' => '/host']), $hosts),
            ...array_map(static fn(string $target): array => $create(['target' => $target, 'source_path' => '/target']), $targets),
        ];
        $changes = [
            ...array_map(static fn(int $uid): array => self::save((string)$uid, ['disabled' => '1']), range(1, 11)),
            self::save('2', ['source_host' => 'third.example']),
            self::save('2', ['source_host' => 'zweite.example']),
            self::save('2', ['target' => 't3://page?uid=103']),
            self::save('2', ['target' => 't3://page?uid=101']),
            self::save('3', ['source_host' => 'second.example']),
            self::save('3', ['source_host' => 'second.example', 'target' => 't3://page?uid=101']),
            self::save('4', ['target' => 't3://page?uid=101']),
            self::save('02', ['disabled' => '0']),
            self::save('999', ['disabled' => '0']),
            self::save('0', ['source_host' => 'second.example', 'target' => '/x']),
            self::save('x', ['source_host' => 'second.example', 'source_path' => '/x', 'target' => '/x', 'pid' => '0']),
            self::commit(['data' => ['sys_redirect' => ['2' => ['source_path' => '/first'], '3' => ['source_path' => '/refused'], 'NEW1' => ['source_host' => 'second.example', 'source_path' => '/third'] + $default]]]),
        ];
        $commands = [
            self::command('3', 'copy', '0'),
            self::command('2', 'copy', '0'),
            self::command('2', 'copy', '100'),
            self::command('4', 'move', '100'),
            self::command('4', 'delete'),
            self::command('3', 'delete'),
            self::command('2', 'delete'),
            self::command('6', 'undelete'),
            self::command('2', 'localize', '1'),
            self::command('999', 'delete'),
        ];
        $short = static fn(array $fields, string $id = 'NEW1'): array => self::save($id, $fields + ['pid' => '0', 'redirect_type' => 'short_url', 'source_host' => 'second.example', 'target' => 't3://page?uid=102']);
        $shortUrls = [
            $short(['source_path' => '/Short']),
            $short(['source_path' => '/Short']),
            $short(['source_path' => 'Short']),
            $short(['source_path' => 'NoSlash']),
            $short(['source_path' => '/Short', 'source_host' => 'zweite.example']),
            $short(['source_path' => '/Short', 'source_host' => '*']),
            $short(['source_path' => '/Foreign', 'source_host' => 'third.example']),
            $short(['source_path' => '/Internal', 'target' => 't3://page?uid=103']),
            $short(['source_path' => '']),
            $short(['source_path' => '0']),
            $short([]),
            $short(['source_path' => '/deleted']),
            $short(['source_path' => '/disabled']),
            $short(['source_path' => ' /Spaces ']),
            $short(['source_path' => ' /Spaces ']),
            $short(['source_path' => '/Overwritten', 'keep_query_parameters' => '0', 'protected' => '0', 'is_regexp' => '1', 'disabled' => '1', 'createdby' => '1']),
            self::save('10', ['source_path' => '/old', 'redirect_type' => 'short_url']),
            self::save('NEW1', ['pid' => '0', 'redirect_type' => 'short_url', 'source_path' => '/HostMissing', 'target' => '/x']),
            self::save('NEW1', ['pid' => '0', 'redirect_type' => 'qrcode', 'source_host' => 'second.example', 'target' => 't3://page?uid=102']),
            self::save('NEW1', ['pid' => '0', 'redirect_type' => 'qrcode', 'source_host' => 'second.example', 'target' => 't3://page?uid=102', 'source_path' => '/own', 'is_regexp' => '1']),
            self::save('NEW1', ['pid' => '0', 'redirect_type' => 'qrcode', 'source_host' => 'third.example', 'target' => 't3://page?uid=102']),
            self::save('9', ['redirect_type' => 'qrcode', 'target' => 't3://page?uid=101']),
        ];
        $source = static fn(string $path, array $fields = [], string $id = 'NEW1'): array => self::save($id, $fields + ['source_path' => $path, 'target' => '/' . $path] + $default);
        $shadowed = [
            $source('/old'),
            $source('/old/'),
            $source('/old', ['source_host' => '*']),
            $source('/everywhere', ['source_host' => '*']),
            $source('/without-host', ['source_host' => '*']),
            $source('/old?a=1', ['respect_query_parameters' => '1']),
            $source('/old/?a=1', ['respect_query_parameters' => '1']),
            $source('/old', ['respect_query_parameters' => '1']),
            $source('#^/x#', ['is_regexp' => '1']),
            $source('#^/x#', ['is_regexp' => '1']),
            $source('#^/x#', ['is_regexp' => '1', 'respect_query_parameters' => '1']),
            $source('/timed', ['starttime' => '2030-01-01T00:00:00Z']),
            $source('/timed', ['starttime' => '2031-01-01T00:00:00Z']),
            $source('/timed', ['endtime' => '2032-01-01T00:00:00Z']),
            $source('/timed'),
            $source('/timed', ['endtime' => '2031-01-01T00:00:00Z']),
            self::save('2', ['disabled' => '1']),
            self::save('2', ['disabled' => '0']),
            self::save('2', ['source_host' => 'zweite.example']),
            self::save('2', ['source_host' => 'second.example']),
            self::command('2', 'delete'),
            self::command('12', 'delete'),
            self::command('2', 'undelete'),
            self::command('13', 'copy', '0'),
        ];
        foreach (['admin', 'redirects'] as $user) {
            yield $user . ' guard' => [self::timed(self::login($user), $guard)];
            yield $user . ' changes' => [self::timed(self::login($user), $changes, $commands)];
            yield $user . ' short urls' => [self::timed(self::login($user), $shortUrls)];
            yield $user . ' shadowed' => [self::timed(self::login($user), $shadowed)];
        }
        $few = [
            ...array_map(static fn(string $host): array => $create(['source_host' => $host, 'source_path' => '/host']), ['*', 'second.example', 'zweite.example', 'zweite-staging.example', 'staging.second.example', 'third.example']),
            ...array_map(static fn(string $target): array => $create(['target' => $target, 'source_path' => '/target']), ['t3://page?uid=101', 't3://page?uid=102', 't3://page?uid=107', 't3://file?uid=1', 't3://file?uid=2']),
            self::save('2', ['disabled' => '1']),
            self::command('4', 'delete'),
        ];
        foreach (['reader', 'below', 'language', 'pages', 'editor'] as $user) {
            yield $user => [self::timed(self::login($user, $user === 'editor' ? 1 : 102), $few)];
        }
    }

    protected static function verify(\stdClass $scenarios): void
    {
        $count = static function (string $scenario) use ($scenarios): array {
            $steps = $scenarios->{$scenario}->steps;
            $first = array_shift($steps);
            $last = end($steps);
            $refused = array_filter($last->database->sys_log, static fn(\stdClass $entry): bool => str_contains($entry->details, 'is disallowed'));
            return [count($last->database->sys_redirect) - count($first->database->sys_redirect), count($refused)];
        };
        [$created, $refused] = $count('admin guard');
        self::achieved($created > 40 && $refused === 0, 'an administrator creates redirects for all hosts and targets: ' . $created . '/' . $refused);
        [$created, $refused] = $count('redirects guard');
        self::achieved($created > 25 && $refused > 15, 'an editor creates some redirects and others are refused: ' . $created . '/' . $refused);
        [$created, $refused] = $count('pages');
        self::achieved($created === 0 && $refused === 0, 'a user without the table creates nothing');
    }
}
