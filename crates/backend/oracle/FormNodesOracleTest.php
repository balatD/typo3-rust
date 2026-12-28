<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/BackendModulesOracleTest.php';
foreach (glob(__DIR__ . '/Extensions/rust_oracle_nodes/Classes/*.php') as $file) {
    require_once $file;
}

/**
 * Records forms with nodes of an extension (`SYS/formEngine/nodeRegistry`): elements, field
 * information, a replaced element of the core, priorities, and wrong registrations.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/FormNodesOracleTest.php
 */
final class FormNodesOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'form-nodes.json';

    protected array $coreExtensionsToLoad = ['fluid_styled_content'];

    protected array $testExtensionsToLoad = ['crates/backend/oracle/Extensions/rust_oracle_nodes'];

    protected function setUp(): void
    {
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        $connection->insert('tx_rustoracle_nodes', ['uid' => 1, 'pid' => 1, 'title' => 'One <b>', 'day' => 1700006400, 'tint' => '#ff8700']);
        $connection->insert('tx_rustoracle_nodes', ['uid' => 2, 'pid' => 1, 'title' => 'Two']);
        $connection->insert('tx_rustoracle_nodes', ['uid' => 3, 'pid' => 1, 'title' => 'Three', 'kind' => '1']);
        foreach ($connection->select(['uid', 'tables_modify', 'tables_select'], 'be_groups')->fetchAllAssociative() as $group) {
            $connection->update('be_groups', [
                'tables_modify' => $group['tables_modify'] . ',tx_rustoracle_nodes',
                'tables_select' => $group['tables_select'] . ',tx_rustoracle_nodes',
            ], ['uid' => $group['uid']]);
        }
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['uniqueIds'] = true;
        return $environment;
    }

    public static function scenarios(): \Generator
    {
        $start = static fn(string $username): array => [
            ['GET', 'https://localhost/typo3/login', ['compare' => false]],
            ['POST', 'https://localhost/typo3/login?loginProvider=1433416747', ['compare' => false, 'body' => [
                'login_status' => 'login',
                'username' => $username,
                'p_field' => '',
                'userident' => self::PASSWORD,
                'loginRefresh' => '',
                '__RequestToken' => '{requestToken}',
                'commandLI' => '',
            ]]],
            ['GET', 'https://localhost/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => 'https://localhost/typo3/login'], 'compare' => false]],
        ];
        $edit = static fn(int $uid, string $command = 'edit', string $columns = ''): array => [
            'GET',
            'https://localhost/typo3/record/edit?token={token:/typo3/record/edit}&edit%5Btx_rustoracle_nodes%5D%5B' . $uid . '%5D=' . $command
                . ($columns !== '' ? '&columnsOnly%5Btx_rustoracle_nodes%5D=' . $columns : ''),
            ['headers' => ['Referer' => 'https://localhost/typo3/main']],
        ];
        foreach (['admin', 'editor'] as $user) {
            yield $user => [[...$start($user), $edit(1), $edit(2), $edit(1, 'new'), $edit(1, 'edit', 'summary,nothing')]];
        }
        yield 'forbidden tags' => [[...$start('admin'), $edit(3)]];
        $registered = static fn(array ...$entries): array => [[...$start('admin'), $edit(1)], [], ['SYS' => ['formEngine' => ['nodeRegistry' => $entries]]]];
        $class = 'TYPO3Tests\\RustOracleNodes\\Information';
        yield 'without priority' => $registered(['nodeName' => 'a', 'class' => $class]);
        yield 'without class' => $registered(['nodeName' => 'a', 'priority' => 1]);
        yield 'priority too high' => $registered(['nodeName' => 'a', 'class' => $class, 'priority' => 101]);
        yield 'priority too low' => $registered(['nodeName' => 'a', 'class' => $class, 'priority' => -1]);
        yield 'priority twice' => $registered(['nodeName' => 'a', 'class' => $class, 'priority' => 7], ['nodeName' => 'a', 'class' => $class, 'priority' => 7]);
    }
}
