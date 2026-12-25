<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/BackendModulesOracleTest.php';
require_once __DIR__ . '/Clock.php';

/**
 * Records how backend users reset their password by mail: the forms, the mails, the links with their
 * signature and expiry, refused users and passwords, the limit of requests, ended sessions, the log
 * and the mails about logins and failed logins.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/PasswordResetOracleTest.php
 */
final class PasswordResetOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'password-reset.json';

    private const HTTPS = 'https://localhost';

    protected function setUp(): void
    {
        $this->configurationToUseInTestInstance['MAIL'] = [
            'transport' => 'mbox',
            'transport_mbox_file' => static::getInstancePath() . '/typo3temp/var/log/mails.mbox',
            'defaultMailFromAddress' => 'typo3@example.com',
            'defaultMailFromName' => 'TYPO3 Oracle',
        ];
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('be_users');
        $user = ['pid' => 0, 'admin' => 0, 'usergroup' => 1, 'lang' => 'default'];
        foreach ([
            3 => ['username' => 'german', 'email' => 'german@example.com', 'realName' => 'Jürgen "JJ" Müller', 'lang' => 'de'],
            4 => ['username' => 'twin1', 'email' => 'twins@example.com'],
            5 => ['username' => 'twin2', 'email' => 'twins@example.com'],
            6 => ['username' => 'hidden', 'email' => 'hidden@example.com', 'disable' => 1],
            7 => ['username' => 'expired', 'email' => 'expired@example.com', 'endtime' => 1000],
            8 => ['username' => 'future', 'email' => 'future@example.com', 'starttime' => 4000000000],
            9 => ['username' => 'gone', 'email' => 'gone@example.com', 'deleted' => 1],
            10 => ['username' => '_cli_', 'email' => 'cli@example.com'],
            11 => ['username' => 'elsewhere', 'email' => 'elsewhere@example.com', 'pid' => 1],
            12 => ['username' => 'without', 'email' => 'without@example.com'],
            13 => ['username' => 'nomail', 'email' => ''],
        ] as $uid => $row) {
            $connection->insert('be_users', ['uid' => $uid] + $row + $user);
        }
    }

    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = parent::observedTables();
        $tables['be_users'] = $connection->executeQuery('SELECT uid, username, password, password_reset_token, lastlogin, uc FROM be_users ORDER BY uid')->fetchAllAssociative();
        // Whether the answer was delayed
        $tables['delay'] = [['delayed' => (int)(Clock::$delay >= 200000 && Clock::$delay <= 3000000)]];
        Clock::$delay = 0;
        return $tables;
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['confVars']['MAIL'] = $GLOBALS['TYPO3_CONF_VARS']['MAIL'];
        return $environment;
    }

    private static function login(string $username, string $password = self::PASSWORD, array $options = []): array
    {
        return ['POST', self::HTTPS . '/typo3/login?loginProvider=1433416747', $options + ['body' => [
            'login_status' => 'login',
            'username' => $username,
            'p_field' => '',
            'userident' => $password,
            'loginRefresh' => '',
            '__RequestToken' => '{requestToken}',
            'commandLI' => '',
        ]]];
    }

    private static function forget(string $email, array $options = [], string $url = '/typo3/login/password-reset/initiate-reset'): array
    {
        return ['POST', self::HTTPS . $url, $options + ['body' => ['email' => $email]]];
    }

    private static function finish(string $password, ?string $repeat = null, string $url = '{url:/typo3/login/password-reset/finish}', array $options = []): array
    {
        return ['POST', self::HTTPS . $url, $options + ['body' => ['password' => $password, 'passwordrepeat' => $repeat ?? $password]]];
    }

    public static function scenarios(): \Generator
    {
        $https = self::HTTPS;
        $reset = '/typo3/login/password-reset/';
        $page = ['GET', $https . '/typo3/login'];
        $form = ['GET', $https . $reset . 'forget'];
        $link = ['GET', $https . '{url:' . $reset . 'validate}'];
        $at = static fn(int $time, array $step): array => [$step[0], $step[1], ['time' => $time] + ($step[2] ?? [])];
        $in = static fn(string $session, array $step): array => [$step[0], $step[1], ['session' => $session] + ($step[2] ?? [])];

        // With the links of the mail, whatever pages came after it
        $mailed = static fn(array ...$steps): array => array_map(static fn(array $step): array => [$step[0], $step[1], ['session' => 'mailed', 'links' => ''] + ($step[2] ?? [])], $steps);

        yield 'reset' => [[
            $page,
            ['GET', $https . '{url:' . $reset . 'forget}'],
            self::forget('editor@example.com', [], '{url:' . $reset . 'initiate-reset}'),
            $link,
            self::finish('New.Password1'),
            // the link works once
            $link,
            self::finish('Other.Password1'),
            $page,
            self::login('editor'),
            self::login('editor', 'New.Password1'),
        ]];
        yield 'signed in elsewhere' => [[
            ...array_map(static fn(array $step): array => $in('editor', $step), [$page, self::login('editor')]),
            ...array_map(static fn(array $step): array => $in('german', $step), [$page, self::login('german')]),
            $form,
            self::forget('editor@example.com'),
            $link,
            self::finish('New.Password1'),
            $in('editor', $page),
            $in('german', $page),
        ]];
        yield 'signed in' => [[
            $page,
            self::login('editor'),
            $form,
            ['POST', $https . $reset . 'initiate-reset', ['body' => ['email' => 'editor@example.com']]],
            ['GET', $https . $reset . 'validate?t=a&i=b&e=4000000000'],
            ['POST', $https . $reset . 'finish?t=a&i=b&e=4000000000', ['body' => ['password' => 'x', 'passwordrepeat' => 'x']]],
        ]];
        yield 'names and languages' => [[
            ['GET', $https . $reset . 'forget', ['headers' => ['Accept-Language' => 'de-DE,de;q=0.9']]],
            self::forget('german@example.com', ['headers' => ['Accept-Language' => 'de-DE,de;q=0.9']]),
            ['GET', $https . '{url:' . $reset . 'validate}', ['headers' => ['Accept-Language' => 'de-DE,de;q=0.9']]],
            self::finish('short', null, '{url:' . $reset . 'finish}', ['headers' => ['Accept-Language' => 'de-DE,de;q=0.9']]),
        ]];
        // Everybody gets the same answer
        foreach ([
            'nobody@example.com', 'twins@example.com', 'hidden@example.com', 'expired@example.com', 'future@example.com', 'gone@example.com', 'cli@example.com', 'elsewhere@example.com',
            'without@example.com', 'admin@example.com', 'EDITOR@example.com', ' editor@example.com', '', '0', 'editor', "editor@example.com\r\nBcc: evil@example.com", '"><script>@example.com', '<b>@example.com',
        ] as $email) {
            yield 'address ' . json_encode($email) => [[$form, self::forget($email)]];
        }
        yield 'deleted user with a password' => [[['GET', $https . $reset . 'forget', ['sql' => ["UPDATE be_users SET password = 'x' WHERE uid = 9"]]], self::forget('gone@example.com')]];
        yield 'user without a password' => [[['GET', $https . $reset . 'forget', ['sql' => ["UPDATE be_users SET password = '' WHERE uid = 12"]]], self::forget('without@example.com')]];
        yield 'address as array' => [[$form, ['POST', $https . $reset . 'initiate-reset', ['body' => ['email' => ['editor@example.com']]]], ['POST', $https . $reset . 'initiate-reset']]];
        yield 'forget with GET' => [[$form, ['GET', $https . $reset . 'initiate-reset?email=editor@example.com'], ['GET', $https . $reset . 'finish']]];
        yield 'administrators' => [[$form, self::forget('admin@example.com'), $link, self::finish('New.Password1')]];
        yield 'administrators not allowed' => [
            [$form, self::forget('admin@example.com')],
            [],
            ['BE' => ['passwordResetForAdmins' => false]],
        ];
        yield 'administrator in the meantime' => [
            [
                $form,
                self::forget('editor@example.com'),
                ...$mailed(
                    ['GET', $https . '{url:' . $reset . 'validate}', ['sql' => ['UPDATE be_users SET admin = 1 WHERE uid = 2']]],
                    self::finish('New.Password1', null, $reset . 'finish?{query:t,i,e:' . $reset . 'validate}'),
                ),
            ],
            [],
            ['BE' => ['passwordResetForAdmins' => false]],
        ];
        yield 'switched off' => [
            [$page, $form, ['POST', $https . $reset . 'initiate-reset', ['body' => ['email' => 'editor@example.com']]], ['GET', $https . $reset . 'validate?t=a&i=b&e=4000000000'], ['POST', $https . $reset . 'finish?t=a&i=b&e=4000000000&redirect=main', ['body' => ['password' => 'x']]]],
            [],
            ['BE' => ['passwordReset' => false]],
        ];
        yield 'nobody with an address' => [[
            ['GET', $https . '/typo3/login', ['sql' => ["UPDATE be_users SET email = ''"]]],
            $form,
        ]];
        yield 'login providers and redirects' => [[
            ['GET', $https . $reset . 'forget?loginProvider=1433416747&redirect=web_layout&redirectParams=id%3D1'],
            self::forget('editor@example.com', [], '{url:' . $reset . 'initiate-reset}'),
            ['GET', $https . '{url:' . $reset . 'validate}&loginProvider=1433416747&redirect=web_layout&redirectParams=id%3D1'],
            self::finish('short'),
        ]];
        yield 'login styling' => [
            [$form, self::forget('nobody@example.com'), ['GET', $https . $reset . 'validate']],
            [],
            ['EXTENSIONS' => ['backend' => [
                'loginLogo' => 'EXT:backend/Resources/Public/Images/typo3_orange.svg', 'loginLogoAlt' => 'Logo', 'loginHighlightColor' => '#abcdef',
                'loginBackgroundImage' => 'EXT:backend/Resources/Public/Images/Backend/typo3-topbar@2x.png', 'loginFootnote' => 'Footnote <b>&</b>',
            ]]],
        ];
        yield 'refused passwords' => [[
            $form,
            self::forget('editor@example.com'),
            $link,
            self::finish(''),
            self::finish('0'),
            self::finish('New.Password1', 'New.Password2'),
            self::finish('short'),
            self::finish('nodigitsornothing'),
            // that of now
            ['POST', $https . '{url:' . $reset . 'finish}', ['body' => ['password' => 'New.Password1']]],
            ['POST', $https . '{url:' . $reset . 'finish}'],
            self::finish('New.Password1'),
        ]];
        yield 'other policy' => [
            [$form, self::forget('editor@example.com'), $link, self::finish('short'), self::finish(self::PASSWORD), self::finish('longer.than.this')],
            [],
            ['BE' => ['passwordPolicy' => 'oracle'], 'SYS' => ['passwordPolicies' => ['oracle' => ['validators' => [
                \TYPO3\CMS\Core\PasswordPolicy\Validator\CorePasswordValidator::class => ['options' => ['minimumLength' => 6]],
                \TYPO3\CMS\Core\PasswordPolicy\Validator\NotCurrentPasswordValidator::class => ['options' => [], 'excludeActions' => []],
            ]]]]],
        ];
        yield 'no policy' => [
            [$form, self::forget('editor@example.com'), $link, self::finish(''), self::finish('x')],
            [],
            ['BE' => ['passwordPolicy' => '']],
        ];
        yield 'forged links' => [[
            $form,
            self::forget('editor@example.com'),
            ...$mailed(
                ['GET', $https . $reset . 'validate'],
                ['GET', $https . $reset . 'validate?{query:t,i:' . $reset . 'validate}'],
                ['GET', $https . $reset . 'validate?{query:t,e:' . $reset . 'validate}'],
                ['GET', $https . $reset . 'validate?{query:i,e:' . $reset . 'validate}'],
                ['GET', $https . $reset . 'validate?{query:t,i:' . $reset . 'validate}&e=4000000000'],
                ['GET', $https . $reset . 'validate?{query:t,e:' . $reset . 'validate}&i=' . sha1('german@example.com3')],
                ['GET', $https . $reset . 'validate?{query:i,e:' . $reset . 'validate}&t=' . str_repeat('a', 96)],
                // the hash of the database is no token
                self::finish('New.Password1', null, $reset . 'finish?{query:t,i:' . $reset . 'validate}&e=4000000000'),
                self::finish('New.Password1', null, $reset . 'finish'),
                // the parameters only count in the URL
                ['POST', $https . $reset . 'finish', ['body' => ['password' => 'New.Password1', 'passwordrepeat' => 'New.Password1', 't' => 'a', 'i' => 'b', 'e' => '4000000000']]],
                // and the passwords in the body
                ['POST', $https . '{url:' . $reset . 'validate}&password=New.Password1&passwordrepeat=New.Password1'],
                ['POST', $https . $reset . 'finish?{query:t,i,e:' . $reset . 'validate}&password=New.Password1&passwordrepeat=New.Password1'],
            ),
        ]];
        yield 'changed address' => [[
            $form,
            self::forget('editor@example.com'),
            ...$mailed(
                ['GET', $https . '{url:' . $reset . 'validate}', ['sql' => ["UPDATE be_users SET email = 'changed@example.com' WHERE uid = 2"]]],
                ['GET', $https . $reset . 'validate?{query:t,e:' . $reset . 'validate}&i=' . sha1('changed@example.com2')],
            ),
        ]];
        yield 'user is disabled later' => [[
            $form,
            self::forget('editor@example.com'),
            ...$mailed(
                ['GET', $https . '{url:' . $reset . 'validate}', ['sql' => ['UPDATE be_users SET disable = 1 WHERE uid = 2']]],
                self::finish('New.Password1', null, $reset . 'finish?{query:t,i,e:' . $reset . 'validate}'),
            ),
        ]];
        yield 'expiry' => [[
            $at(0, $form),
            $at(0, self::forget('editor@example.com')),
            $at(7200, $link),
            $at(7201, $link),
            $at(7201, self::finish('New.Password1', null, $reset . 'finish?{query:t,i,e:' . $reset . 'validate}')),
            $at(7200, self::finish('New.Password1', null, $reset . 'finish?{query:t,i,e:' . $reset . 'validate}')),
        ]];
        yield 'new link' => [[
            $form,
            self::forget('editor@example.com', []),
            $in('first', ['GET', $https . '{url:' . $reset . 'validate}', ['links' => '']]),
            $form,
            self::forget('editor@example.com'),
            $in('first', ['GET', $https . '{url:' . $reset . 'finish}']),
            $in('first', self::finish('New.Password1')),
            $link,
        ]];
        yield 'login ends the link' => [[
            $form,
            self::forget('editor@example.com'),
            $in('other', $page),
            $in('other', self::login('editor')),
            $link,
        ]];
        yield 'three times in half an hour' => [[
            $at(0, $form),
            $at(0, self::forget('editor@example.com')),
            $at(1, self::forget('nobody@example.com')),
            $at(2, $form),
            $at(2, self::forget('editor@example.com')),
            $at(3, $form),
            $at(3, self::forget('editor@example.com')),
            $at(4, $form),
            $at(4, self::forget('editor@example.com')),
            // the address counts, not the user
            $at(5, $form),
            $at(5, self::forget('twins@example.com')),
        ]];
        yield 'mail server without answer' => [
            [$form, self::forget('editor@example.com'), $form, self::forget('nobody@example.com')],
            [],
            ['MAIL' => ['transport' => 'smtp', 'transport_smtp_server' => '127.0.0.1:1']],
        ];
        yield 'sender without configuration' => [
            [$form, self::forget('editor@example.com')],
            [],
            ['SYS' => ['sitename' => ''], 'MAIL' => ['defaultMailFromAddress' => 'default@example.com', 'defaultMailFromName' => '', 'defaultMailReplyToAddress' => 'reply@example.com', 'defaultMailReplyToName' => 'Reply', 'format' => 'plain']],
        ];

        $warning = static fn(int $mode, string $address = 'warn@example.com'): array => ['BE' => ['warning_mode' => $mode, 'warning_email_addr' => $address]];
        foreach ([1, 2, 3, 4, 0] as $mode) {
            foreach (['admin', 'editor'] as $username) {
                yield 'warning mode ' . $mode . ' for ' . $username => [[$page, self::login($username)], [], $warning($mode)];
            }
        }
        yield 'warning to several' => [[$page, self::login('admin')], [], $warning(1, 'one@example.com,Two <two@example.com>, three@example.com')];
        yield 'warning to nobody' => [[$page, self::login('admin')], [], $warning(1, '')];
        yield 'warning to an invalid address' => [[$page, self::login('admin'), $page], [], $warning(1, 'invalid')];
        yield 'warning without mail server' => [
            [$page, self::login('admin')],
            [],
            $warning(1) + ['MAIL' => ['transport' => 'smtp', 'transport_smtp_server' => '127.0.0.1:1']],
        ];
        yield 'mail at login' => [[
            ['GET', $https . '/typo3/login', ['sql' => ["UPDATE be_users SET uc = '" . serialize(['emailMeAtLogin' => 1]) . "' WHERE uid IN (2, 3)"]]],
            self::login('editor'),
            // only for logins
            ['GET', $https . '/typo3/login'],
            $in('german', $page),
            $in('german', self::login('german')),
        ]];
        yield 'mail at login by default' => [[$page, self::login('editor')], ['editor' => 'setup.default.emailMeAtLogin = 1']];
        yield 'mail at login forced' => [[$page, self::login('editor')], ['editor' => 'setup.override.emailMeAtLogin = 1']];
        yield 'mail at login and warning' => [[
            ['GET', $https . '/typo3/login', ['sql' => ["UPDATE be_users SET uc = '" . serialize(['emailMeAtLogin' => 1]) . "' WHERE uid IN (1, 13)"]]],
            self::login('admin'),
            $in('nomail', $page),
            $in('nomail', self::login('nomail')),
        ], [], $warning(1)];

        $wrong = static fn(int $time, string $username = 'editor'): array => [
            $in('try ' . $time, $at($time, $page)),
            $in('try ' . $time, $at($time, self::login($username, 'wrong'))),
        ];
        $unlimited = ['BE' => ['warning_email_addr' => 'warn@example.com', 'loginRateLimit' => 0]];
        yield 'failed logins' => [[
            ...$wrong(0),
            ...$wrong(1, 'nobody'),
            ...$wrong(2, '<b>100%s</b>'),
            // more than three within an hour
            ...$wrong(3),
            ...$wrong(4),
            ...$wrong(5),
            ...$wrong(6),
            ...$wrong(7),
            ...$wrong(8),
            $at(9, $page),
            $at(9, self::login('editor')),
        ], [], $unlimited];
        yield 'visitor after failed logins' => [[
            ['GET', $https . '/typo3/login', ['sql' => array_fill(0, 5, "INSERT INTO sys_log (type, action, tstamp, details, log_data) VALUES (255, 3, 4000000000, 'x', '')")]],
            ['POST', $https . '/typo3/login', ['body' => ['login_status' => 'login', 'username' => 'editor', 'userident' => 'wrong', '__RequestToken' => 'invalid']]],
            self::login('editor', 'wrong'),
        ], [], $unlimited];
        yield 'failed logins over time' => [[
            ...$wrong(0),
            ...$wrong(1000),
            ...$wrong(2000),
            ...$wrong(3600),
            ...$wrong(3601),
        ], [], $unlimited];
        yield 'failed logins to an invalid address' => [[...$wrong(0), ...$wrong(1), ...$wrong(2), ...$wrong(3), ...$wrong(4)], [], ['BE' => ['warning_email_addr' => 'one@example.com,two@example.com', 'loginRateLimit' => 0]]];
        yield 'failed logins without mail server' => [
            [...$wrong(0), ...$wrong(1), ...$wrong(2), ...$wrong(3), ...$wrong(4)],
            [],
            $unlimited + ['MAIL' => ['transport' => 'smtp', 'transport_smtp_server' => '127.0.0.1:1']],
        ];
    }

    #[\PHPUnit\Framework\Attributes\DataProvider('scenarios')]
    #[\PHPUnit\Framework\Attributes\Test]
    public function record(array $steps, array $tsConfig = [], array $configuration = []): void
    {
        @mkdir(Environment::getVarPath() . '/log', 0777, true);
        parent::record($steps, $tsConfig, $configuration);
    }
}
