<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Form;

use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\RustOracle\Backend\BackendModulesOracleTest;
use TYPO3\CMS\RustOracle\Extbase\ExtbaseRecording;

require_once __DIR__ . '/../../backend/oracle/BackendModulesOracleTest.php';
require_once __DIR__ . '/../../extbase/oracle/ExtbaseRecording.php';

/**
 * Records writes to `form_definition` that do not come from the storage of the forms: an administrator and an editor
 * who may change the table send them to the DataHandler.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/form/oracle/FormDataHandlerOracleTest.php
 */
final class FormDataHandlerOracleTest extends BackendModulesOracleTest
{
    use ExtbaseRecording;

    protected const FIXTURE = '../../../form/tests/fixtures/form-data-handler.json';

    protected function setUp(): void
    {
        $this->coreExtensionsToLoad[] = 'form';
        parent::setUp();
        $this->importCSVDataSet(__DIR__ . '/Fixtures/definitions.csv');
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('be_groups');
        $connection->update('be_groups', [
            'tables_select' => 'pages,tt_content,sys_category,backend_layout,form_definition',
            'tables_modify' => 'pages,tt_content,sys_category,form_definition',
        ], ['uid' => 1]);
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['uniqueIds'] = true;
        $environment['confVars']['EXTCONF']['extbase'] = $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['extbase'];
        $environment['persistenceClasses'] = self::persistenceClasses($this->get(PackageManager::class));
        $hooks = $GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_tcemain.php'] ?? [];
        foreach (['processDatamapClass', 'processCmdmapClass', 'checkModifyAccessList'] as $list) {
            $environment['dataHandlerHooks'][$list] = array_values($hooks[$list] ?? []);
        }
        return $environment;
    }

    protected function observedTables(): array
    {
        // DataHandler repeats the errors its user caused in the same second
        time_sleep_until(time() + 1);
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = parent::observedTables();
        foreach ([
            'form_definition' => '*',
            'sys_history' => 'uid, tablename, recuid, actiontype, userid, history_data',
            'tt_content' => 'uid, pid, header',
        ] as $table => $columns) {
            $tables[$table] = $connection->executeQuery('SELECT ' . $columns . ' FROM ' . $table . ' ORDER BY uid')->fetchAllAssociative();
        }
        return $tables;
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $referer = ['headers' => ['Referer' => $https . '/typo3/main']];
        $start = static fn(string $username): array => [
            ['GET', $https . '/typo3/login', ['compare' => false]],
            ['POST', $https . '/typo3/login?loginProvider=1433416747', ['body' => [
                'login_status' => 'login',
                'username' => $username,
                'p_field' => '',
                'userident' => self::PASSWORD,
                'loginRefresh' => '',
                '__RequestToken' => '{requestToken}',
                'commandLI' => '',
            ]]],
            ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login'], 'compare' => false]],
            ['GET', $https . '/typo3/module/content/records?token={token:/typo3/module/content/records}&id=1', $referer + ['compare' => false]],
        ];
        $commit = static fn(array $body): array => ['POST', $https . '/typo3/record/commit?token={token:/typo3/record/commit}&redirect=/typo3/main', $referer + ['body' => $body]];
        $data = static fn(string $id, array $fields): array => $commit(['data' => ['form_definition' => [$id => $fields]]]);
        $command = static fn(string $id, string $command, string $value = '1'): array => $commit(['cmd' => ['form_definition' => [$id => [$command => $value]]]]);
        $form = ['pid' => '0', 'label' => 'Direct', 'identifier' => 'direct', 'configuration' => '{"type":"Form","identifier":"direct"}'];
        $steps = [
            $data('NEW1', $form),
            $data('NEW1', ['pid' => '1'] + $form),
            $data('1', ['label' => 'Changed']),
            $data('1', ['configuration' => '{"type":"Form","identifier":"contact","finishers":[]}']),
            $data('1', ['identifier' => 'survey', 'deleted' => '1']),
            $data('3', ['deleted' => '0']),
            ...array_map(static fn(string $id): array => $data($id, ['label' => 'Changed']), ['0', '-1', '01', '1 ', '1.0', '+1', '999', '1_2', 'x']),
            $data('1,2', ['label' => 'Changed']),
            $commit(['data' => [
                'tt_content' => ['1' => ['header' => 'Beside a form']],
                'form_definition' => ['1' => ['label' => 'Changed'], 'NEW1' => $form, '2' => ['label' => 'Changed']],
                'sys_category' => ['1' => ['title' => 'Beside a form']],
            ]]),
            ['GET', $https . '/typo3/record/commit?token={token:/typo3/record/commit}&data%5Bform_definition%5D%5B1%5D%5Blabel%5D=Changed&redirect=/typo3/main', $referer],
            $command('1', 'delete'),
            $command('999', 'delete'),
            $command('3', 'delete'),
            $command('1', 'delete', '0'),
            $command('3', 'undelete'),
            $command('1', 'copy', '0'),
            $command('1', 'copy', '1'),
            $command('1', 'move', '1'),
            $command('1', 'move', '-2'),
            $command('1', 'localize', '1'),
            $command('1', 'copyToLanguage', '1'),
            $commit(['cmd' => ['form_definition' => ['1' => ['delete' => '1'], '2' => ['delete' => '1']], 'tt_content' => ['3' => ['delete' => '1']]]]),
            $commit(['data' => ['form_definition' => ['1' => ['label' => 'Changed']]], 'cmd' => ['form_definition' => ['1' => ['delete' => '1']]]]),
        ];
        yield 'admin' => [[...$start('admin'), ...$steps]];
        yield 'editor' => [[...$start('editor'), ...$steps]];
    }
}
