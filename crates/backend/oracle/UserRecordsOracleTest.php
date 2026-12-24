<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Backend\CodeEditor\CodeEditor;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/BackendModulesOracleTest.php';
require_once __DIR__ . '/SudoModeRecording.php';

/**
 * Records the record forms of be_users, be_groups, sys_filemounts, fe_users and fe_groups with the
 * extensions of the demo instance: new and existing records, system maintainers, the own record,
 * saving with and without step-up authentication, and an editor who may not open them.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/UserRecordsOracleTest.php
 */
final class UserRecordsOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'user-records.json';

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'felogin', 'rte_ckeditor', 'filelist', 'info', 'setup', 'belog', 'beuser', 'tstemplate', 'viewpage'];

    protected array $testExtensionsToLoad = [];

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['sitename' => 'Rust Modules', 'systemMaintainers' => [1, 5]],
    ];

    protected function setUp(): void
    {
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('be_users');
        $connection->executeStatement("UPDATE be_groups SET groupMods = groupMods || ',user_setup', tables_modify = tables_modify || ',be_users,be_groups,sys_filemounts,fe_users,fe_groups', tables_select = tables_select || ',be_users,be_groups,sys_filemounts,fe_users,fe_groups'");
        $connection->insert('be_users', ['uid' => 4, 'pid' => 0, 'username' => 'second', 'admin' => 1, 'email' => 'second@example.com', 'lang' => 'default']);
        $connection->insert('be_users', ['uid' => 5, 'pid' => 0, 'username' => 'maintainer', 'admin' => 0, 'email' => '', 'lang' => 'de', 'usergroup' => '1', 'disable' => 1, 'starttime' => 4102444800, 'TSconfig' => 'options.a = <b>']);
        $connection->insert('sys_filemounts', ['uid' => 1, 'pid' => 0, 'title' => 'Mount <b>one</b>', 'identifier' => '1:/user_upload/', 'read_only' => 1]);
        $connection->insert('fe_groups', ['uid' => 1, 'pid' => 6, 'title' => 'Members', 'description' => 'A "group"']);
        $connection->insert('fe_groups', ['uid' => 2, 'pid' => 6, 'title' => 'Sub group', 'subgroup' => '1']);
        $connection->insert('fe_users', ['uid' => 1, 'pid' => 6, 'username' => 'member', 'password' => 'x', 'usergroup' => '1', 'name' => 'A <i>member</i>', 'email' => 'member@example.com', 'lastlogin' => 1700000000, 'starttime' => 4102444800]);
    }

    protected function environment(): array
    {
        return parent::environment() + [
            'uniqueIds' => true,
            'maxUploadFileSize' => GeneralUtility::getMaxUploadFileSize(),
            'codeEditor' => json_decode(json_encode((new \ReflectionMethod(CodeEditor::class, 'buildConfiguration'))->invoke(GeneralUtility::makeInstance(CodeEditor::class))), true),
        ];
    }

    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = SudoModeRecording::sessions(parent::observedTables());
        foreach ([
            'be_users' => 'uid, username, password, email, realName, disable, admin, usergroup, deleted, lastlogin, uc, user_settings',
            'be_groups' => 'uid, title, description, hidden, groupMods, tables_modify, deleted',
            'sys_filemounts' => 'uid, title, identifier, read_only, hidden, deleted',
            'fe_users' => 'uid, pid, username, password, usergroup, name, email, disable, deleted',
            'fe_groups' => 'uid, pid, title, subgroup, hidden, deleted',
        ] as $table => $columns) {
            $tables[$table] = $connection->executeQuery('SELECT ' . $columns . ' FROM ' . $table . ' ORDER BY uid')->fetchAllAssociative();
        }
        return $tables;
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $headers = ['headers' => ['Referer' => $https . '/typo3/main']];
        $with = static fn(array $step, array $options): array => [$step[0], $step[1], $options + $step[2]];
        $start = static fn(string $username): array => [
            ['GET', $https . '/typo3/login', ['compare' => false]],
            ['POST', $https . '/typo3/login?loginProvider=1433416747', ['compare' => false, 'body' => [
                'login_status' => 'login',
                'username' => $username,
                'p_field' => '',
                'userident' => self::PASSWORD,
                'loginRefresh' => '',
                '__RequestToken' => '{requestToken}',
                'commandLI' => '',
            ]]],
            ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login'], 'compare' => false]],
            ['GET', $https . '/typo3/module/content/records?token={token:/typo3/module/content/records}&id=6', $headers + ['compare' => false]],
        ];
        $url = static fn(string $table, int $uid, string $command): string => $https . '/typo3/record/edit?token={token:/typo3/record/edit}&'
            . http_build_query(['edit' => [$table => [$uid => $command]], 'returnUrl' => '/typo3/module/content/records?id=6']);
        $edit = static fn(string $table, int $uid): array => ['GET', $url($table, $uid, 'edit'), $headers];
        $new = static fn(string $table, int $page): array => ['GET', $url($table, $page, 'new'), $headers];
        // The form stays open after "save"
        $save = static fn(string $table, int|string $uid, array $fields, int $page = 0): array => [
            'POST',
            is_int($uid) ? $url($table, $uid, 'edit') : $url($table, $page, 'new'),
            $headers + ['body' => ['data' => [$table => [$uid => $fields]], 'closeDoc' => '0', 'doSave' => '1', '_savedok' => '1']],
        ];
        $follow = static fn(string $path): array => ['GET', $https . '{url:' . $path . '}', $headers];
        $verify = static fn(string $password): array => ['POST', $https . '{url:/typo3/ajax/sudo-mode/verify}', $headers + ['body' => ['password' => $password]]];
        $dialog = $follow('/typo3/sudo-mode/module');
        $apply = $follow('/typo3/sudo-mode/apply');
        $forms = [
            $new('be_users', 0),
            // the own record, a system maintainer
            $edit('be_users', 1),
            $edit('be_users', 2),
            $edit('be_users', 4),
            // a maintainer who is no administrator
            $edit('be_users', 5),
            $edit('be_users', 99),
            $new('be_groups', 0),
            $edit('be_groups', 1),
            $new('sys_filemounts', 0),
            $edit('sys_filemounts', 1),
            $new('fe_users', 6),
            $edit('fe_users', 1),
            $new('fe_groups', 6),
            $edit('fe_groups', 1),
            $edit('fe_groups', 2),
        ];
        yield 'admin' => [[...$start('admin'), ...$forms]];
        yield 'admin who is no system maintainer' => [[...$start('second'), $edit('be_users', 1), $edit('be_users', 4), $edit('be_users', 5), $save('be_users', 5, ['realName' => 'By another', 'admin' => '1'])]];
        yield 'editor' => [[...$start('editor'), ...$forms, $save('be_users', 2, ['realName' => 'Own', 'admin' => '1']), $save('be_groups', 1, ['title' => 'Changed']), $save('sys_filemounts', 1, ['title' => 'Changed'])]];
        yield 'harmless fields' => [[
            ...$start('admin'),
            $save('be_users', 2, ['realName' => 'New <b>name</b>']),
            $save('be_users', 1, ['realName' => 'Myself']),
            $save('be_groups', 1, ['description' => 'New "description"']),
            $save('sys_filemounts', 1, ['title' => 'Renamed', 'read_only' => '0']),
            $save('fe_users', 1, ['name' => 'Renamed', 'usergroup' => '1,2']),
            $save('fe_groups', 2, ['title' => 'Renamed', 'subgroup' => '']),
        ]];
        foreach (['email' => 'changed@example.com', 'password' => 'Password.1'] as $field => $value) {
            yield 'step-up for the ' . $field => [[
                ...$start('admin'),
                $save('be_users', 2, [$field => $value, 'realName' => 'Changed']),
                $dialog,
                $verify('wrong'),
                $verify(self::PASSWORD),
                $apply,
                $edit('be_users', 2),
            ]];
        }
        yield 'new records' => [[
            ...$start('admin'),
            $save('be_users', 'NEW1', ['pid' => '0', 'username' => 'fresh', 'password' => 'Password.1', 'email' => 'fresh@example.com', 'usergroup' => '1']),
            $dialog,
            $verify(self::PASSWORD),
            $apply,
            $save('be_groups', 'NEW2', ['pid' => '0', 'title' => 'Fresh group']),
            $save('sys_filemounts', 'NEW3', ['pid' => '0', 'title' => 'Fresh mount', 'identifier' => '1:/']),
            $save('fe_users', 'NEW4', ['pid' => '6', 'username' => 'visitor', 'password' => 'Password.1', 'usergroup' => '1'], 6),
            $save('fe_groups', 'NEW5', ['pid' => '6', 'title' => 'Visitors'], 6),
        ]];
        yield 'multi-factor authentication' => [[
            ...$start('admin'),
            $with($edit('be_users', 2), ['sql' => ["UPDATE be_users SET mfa = '{\"totp\":{\"secret\":\"x\",\"active\":false}}' WHERE uid = 2"]]),
            $with($edit('be_users', 1), ['sql' => ["UPDATE be_users SET mfa = '{\"totp\":{\"secret\":\"x\",\"active\":false}}' WHERE uid = 1"]]),
            $with($edit('be_users', 4), ['sql' => ["UPDATE be_users SET mfa = '{\"totp\":{\"secret\":\"x\",\"active\":true}}' WHERE uid = 4"], 'ported' => false]),
        ]];
    }
}
