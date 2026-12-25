<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Crypto\PasswordHashing\PasswordHashFactory;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/MfaOracleTest.php';
require_once __DIR__ . '/Extensions/rust_oracle_listeners/Classes/DataHandlerHook.php';
require_once __DIR__ . '/Extensions/rust_oracle_listeners/Classes/Listeners.php';

/**
 * Records what event listeners of an extension do to logins with their second step, password resets,
 * new passwords and the mails about them: what they see, when they run compared to the listeners of
 * the core, and what a request does when one of them fails.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/LoginListenersOracleTest.php
 */
final class LoginListenersOracleTest extends MfaOracleTest
{
    protected const FIXTURE = 'login-listeners.json';

    protected array $testExtensionsToLoad = ['crates/backend/oracle/Extensions/rust_oracle_listeners'];

    protected function setUp(): void
    {
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $editor = $connection->select(['password'], 'be_users', ['uid' => 2])->fetchOne();
        $new = GeneralUtility::makeInstance(PasswordHashFactory::class)->getDefaultHashInstance('BE')->getHashedPassword('New.Password1');
        $mfa = json_encode(['totp' => ['secret' => self::SECRET, 'active' => true, 'created' => 1700000000, 'updated' => 1700000000]]);
        foreach ([
            20 => ['username' => 'banned', 'email' => 'banned@example.com', 'mfa' => $mfa],
            21 => ['username' => 'broken second step', 'mfa' => $mfa],
            22 => ['username' => 'reuse', 'email' => 'reuse@example.com', 'password' => $new],
            23 => ['username' => 'broken password', 'email' => 'broken-password@example.com'],
            24 => ['username' => 'broken reset', 'email' => 'broken-reset@example.com'],
            25 => ['username' => 'broken mail', 'email' => 'broken@example.com', 'uc' => serialize(['emailMeAtLogin' => 1])],
        ] as $uid => $row) {
            $connection->insert('be_users', ['uid' => $uid, 'pid' => 0, 'usergroup' => 1, 'lang' => 'default', 'options' => 3] + $row + ['password' => $editor]);
        }
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        foreach (['processDatamapClass', 'processCmdmapClass', 'checkModifyAccessList'] as $list) {
            $environment['dataHandlerHooks'][$list] = array_values($GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_tcemain.php'][$list]);
        }
        return $environment;
    }

    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = parent::observedTables();
        $tables['be_users'] = $connection->executeQuery('SELECT uid, username, password, mfa, password_reset_token, lastlogin, uc FROM be_users ORDER BY uid')->fetchAllAssociative();
        $tables['fe_users'] = $connection->executeQuery('SELECT uid, username, password FROM fe_users ORDER BY uid')->fetchAllAssociative();
        return $tables;
    }

    public static function scenarios(): \Generator
    {
        $https = self::HTTPS;
        $referer = ['headers' => ['Referer' => $https . '/typo3/main']];
        $loginPage = ['GET', $https . '/typo3/login', ['compare' => false]];
        $login = static fn(string $username, string $password = self::PASSWORD, string $token = '{requestToken}'): array => ['POST', $https . '/typo3/login?loginProvider=1433416747', ['body' => [
            'login_status' => 'login', 'username' => $username, 'p_field' => '', 'userident' => $password, 'loginRefresh' => '', '__RequestToken' => $token, 'commandLI' => '',
        ]]];
        $main = ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login'], 'compare' => false]];
        $second = [['GET', $https . '{url:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login']]], ['GET', $https . '{url:/typo3/auth/mfa}', $referer]];
        $verify = static fn(int $offset): array => ['POST', $https . '/typo3/auth/mfa?token={token:/typo3/auth/mfa}&action=verify', $referer + ['body' => ['identifier' => 'totp', 'totp' => '{totp:' . self::SECRET . ':' . $offset . '}']]];
        $overview = ['GET', $https . '/typo3/login'];
        $warnings = ['BE' => ['warning_email_addr' => 'warn@example.com', 'warning_mode' => 1, 'loginRateLimit' => 0]];

        yield 'login' => [[$loginPage, $login('editor'), $main]];
        yield 'login with mail' => [[$loginPage, $login('editor'), $main], [], $warnings];
        yield 'failed logins' => [[
            $loginPage,
            ...array_fill(0, 5, $login('editor', 'wrong')),
            $login('editor', self::PASSWORD, 'invalid'),
            $overview,
        ], [], $warnings];
        yield 'login without valid token in a session' => [[$loginPage, $login('editor'), $main, $login('admin', self::PASSWORD, 'invalid'), $overview], [], $warnings];
        yield 'login without valid token before the second step' => [[$loginPage, $login('totp'), ...$second, $login('admin', self::PASSWORD, 'invalid')], [], $warnings];
        $loginPage[2]['sql'] = ["UPDATE be_users SET mfa = '' WHERE uid = 20"];
        yield 'refused login' => [[$loginPage, $login('banned'), $overview, $main], [], $warnings];
        unset($loginPage[2]['sql']);
        yield 'refused mail about a login' => [[$loginPage, $login('broken mail'), $main]];
        yield 'second step' => [[$loginPage, $login('totp'), ...$second, $verify(5), $verify(5), $verify(0), $overview]];
        yield 'locked second step' => [[$loginPage, $login('totp'), ...$second, $verify(5), $verify(5), $verify(5), $verify(0)], [], $warnings];
        // Refused after the second step only, which is passed nevertheless
        $refused = $verify(0);
        $refused[2]['sql'] = ["UPDATE be_users SET username = 'banned' WHERE uid = 3", 'DELETE FROM be_users WHERE uid = 20'];
        yield 'refused second step' => [[$loginPage, $login('totp'), ...$second, $refused, $overview, $main]];
        yield 'broken second step' => [[$loginPage, $login('broken second step'), ...$second, $verify(5), $verify(0), $overview]];

        $reset = '/typo3/login/password-reset/';
        $change = static fn(string $password): array => ['POST', $https . '{url:' . $reset . 'finish}', ['body' => ['password' => $password, 'passwordrepeat' => $password]]];
        // "reuse" has the new password already
        foreach (['editor', 'reuse', 'broken-password', 'broken-reset'] as $name) {
            yield 'password reset ' . $name => [[
                ['GET', $https . $reset . 'forget'],
                ['POST', $https . $reset . 'initiate-reset', ['body' => ['email' => $name . '@example.com']]],
                ['GET', $https . '{url:' . $reset . 'validate}'],
                $change('short'),
                $change('New.Password1'),
            ]];
        }
        yield 'refused mail of a password reset' => [[
            ['GET', $https . $reset . 'forget'],
            ['POST', $https . $reset . 'initiate-reset', ['body' => ['email' => 'broken@example.com']]],
        ]];

        $users = static fn(string $id, array $fields): array => ['POST', $https . '/typo3/ajax/record/process?token={token:/typo3/ajax/record/process}', $referer + ['body' => ['data' => ['fe_users' => [$id => $fields]]]]];
        yield 'new passwords of website users' => [[
            $loginPage,
            $login('admin'),
            $main,
            $users('1', ['password' => 'New.Password1']),
            $users('1', ['password' => 'short', 'username' => 'renamed', 'first_name' => 'First', 'last_name' => 'Last']),
            $users('1', ['password' => 'New.Password2', 'username' => 'broken password']),
        ]];
        $setup = '/typo3/module/user/setup';
        $settings = static fn(array $fields): array => ['POST', $https . $setup . '?token={token:' . $setup . '}', $referer + ['body' => [
            'data' => ['be_users_settings' => [2 => $fields], 'save' => '1', 'setValuesToDefault' => '0'],
            'formToken' => '{field:formToken}',
        ]]];
        yield 'user settings' => [[
            $loginPage,
            $login('editor'),
            $main,
            ['GET', $https . $setup . '?token={token:' . $setup . '}', $referer],
            $settings(['be_users__realName' => 'Changed', 'user_settings__titleLen' => '50']),
            $settings(['be_users__password' => 'New.Password1', 'user_settings__password2' => 'New.Password1']),
        ]];
    }
}
