<?php

/*
 * Records the command `backend:resetpassword`: the mails, and what it refuses.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/ResetCommandOracleTest.php
 */

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/BackendModulesOracleTest.php';
require_once __DIR__ . '/Clock.php';

final class ResetCommandOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'reset-command.json';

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
        foreach ([3 => 'one', 4 => 'two'] as $uid => $name) {
            $connection->insert('be_users', ['uid' => $uid, 'pid' => 0, 'username' => $name, 'email' => 'twins@example.com']);
        }
    }

    protected function observedTables(): array
    {
        $tables = parent::observedTables();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('be_users');
        $tables['be_users'] = $connection->executeQuery('SELECT uid, username, password, password_reset_token, lastlogin, uc FROM be_users ORDER BY uid')->fetchAllAssociative();
        return $tables;
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['confVars']['MAIL'] = $GLOBALS['TYPO3_CONF_VARS']['MAIL'];
        return $environment;
    }

    public static function scenarios(): \Generator
    {
        $command = static fn(string ...$arguments): array => ['COMMAND', implode(' ', $arguments), ['tokens' => ['backend:resetpassword', ...$arguments]]];
        yield 'mails' => [[
            // The address of the site: with that of the backend, as the help says, the links have "typo3/" twice
            $command('https://localhost/', 'editor@example.com'),
            ['GET', 'https://localhost{url:/typo3/login/password-reset/validate}'],
            $command('http://www.example.com', 'editor@example.com'),
            $command('https://www.example.com:8443/cms/', 'twins@example.com'),
        ]];
        yield 'refused' => [[
            $command('https://localhost/typo3/', 'nobody@example.com'),
            $command('https://localhost/typo3/', 'nobody'),
            $command('localhost', 'editor@example.com'),
            $command('/typo3/', 'editor@example.com'),
            $command('https://localhost/typo3/'),
        ]];
    }
}
