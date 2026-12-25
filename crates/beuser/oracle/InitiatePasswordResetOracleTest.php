<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Beuser;

use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/BeuserOracleTest.php';

/**
 * Records administrators who send users the mail to reset their password.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/beuser/oracle/InitiatePasswordResetOracleTest.php
 */
final class InitiatePasswordResetOracleTest extends BeuserOracleTest
{
    protected const FIXTURE = '../../../beuser/tests/fixtures/initiate-password-reset.json';

    protected function setUp(): void
    {
        $this->configurationToUseInTestInstance['MAIL'] = [
            'transport' => 'mbox',
            'transport_mbox_file' => static::getInstancePath() . '/typo3temp/var/log/mails.mbox',
            'defaultMailFromAddress' => 'typo3@example.com',
        ];
        parent::setUp();
        @mkdir(Environment::getVarPath() . '/log', 0777, true);
    }

    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = parent::observedTables();
        $tables['be_users'] = $connection->executeQuery('SELECT uid, username, password_reset_token FROM be_users ORDER BY uid')->fetchAllAssociative();
        return $tables;
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $referer = ['headers' => ['Referer' => $https . '/typo3/main']];
        $path = '/typo3/module/users/management';
        $users = static fn(string $action, ?array $body = null): array => [
            $body === null ? 'GET' : 'POST',
            $https . $path . '?token={token:' . $path . '}&controller=BackendUser&action=' . $action,
            $referer + ($body !== null ? ['body' => $body] : []),
        ];
        $start = static fn(string $username): array => [
            ['GET', $https . '/typo3/login', ['compare' => false]],
            ['POST', $https . '/typo3/login?loginProvider=1433416747', ['body' => [
                'login_status' => 'login', 'username' => $username, 'p_field' => '', 'userident' => self::PASSWORD, 'loginRefresh' => '', '__RequestToken' => '{requestToken}', 'commandLI' => '',
            ]]],
            ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login'], 'compare' => false]],
        ];
        $reset = static fn(string $uid): array => $users('initiatePasswordReset', ['user' => $uid]);
        $link = ['GET', $https . '{url:/typo3/login/password-reset/validate}', ['session' => 'user', 'links' => '']];

        yield 'resets' => [[
            ...$start('admin'),
            $users('list'),
            $reset('2'),
            $users('list'),
            $link,
            // two have this address
            $reset('13'),
            $users('initiatePasswordReset&user=12'),
            $reset('12'),
            $reset('12'),
            $reset('12'),
            // too often, which the message does not say
            $reset('12'),
            $users('list'),
        ]];
        yield 'without mail server' => [
            [...$start('admin'), $users('list'), $reset('2')],
            [],
            ['MAIL' => ['transport' => 'smtp', 'transport_smtp_server' => '127.0.0.1:1']],
        ];
        yield 'administrators' => [
            [...$start('admin'), $users('list'), $reset('3'), $reset('1')],
            [],
            ['BE' => ['passwordResetForAdmins' => true]],
        ];
        // The setting is only about the form of the login
        yield 'switched off' => [
            [...$start('admin'), $users('list'), $reset('2')],
            [],
            ['BE' => ['passwordReset' => false]],
        ];
    }
}
