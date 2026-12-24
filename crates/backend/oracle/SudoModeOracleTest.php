<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/BackendModulesOracleTest.php';
require_once __DIR__ . '/SudoModeRecording.php';

/**
 * Records step-up authentication ("sudo mode"): writes to guarded fields of backend users,
 * groups and content elements through the forms, AJAX requests, copies and the record history,
 * guarded routes and modules, the password check, claims and grants with their expiry, scope and
 * session, and the sessions a changed password ends.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/SudoModeOracleTest.php
 */
final class SudoModeOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'sudo-mode.json';

    private const INSTALL_TOOL_PASSWORD = 'installer';

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'install'];

    protected array $testExtensionsToLoad = [
        'crates/backend/oracle/Extensions/rust_oracle_sudo_mode',
    ];

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['sitename' => 'Rust Modules', 'systemMaintainers' => [1]],
        // the hash of "installer"
        'BE' => ['installToolPassword' => '$2y$10$BxIQdM4p/I/psJaqBmrz1OCQ/KCmVeYHvxplkSYU4MOGlpcg1/J0e'],
    ];

    protected function setUp(): void
    {
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('be_groups');
        $connection->executeStatement("UPDATE be_groups SET non_exclude_fields = non_exclude_fields || ',tt_content:subheader,tt_content:header_link,tt_content:rowDescription'");
        $connection->insert('be_users', ['uid' => 3, 'pid' => 0, 'username' => 'second', 'admin' => 1, 'email' => 'second@example.com', 'lang' => 'default']);
        $connection->insert('fe_users', ['uid' => 1, 'pid' => 6, 'username' => 'member', 'password' => 'x']);
        foreach ([1, 2] as $member) {
            $connection->insert('fe_sessions', ['ses_id' => 'session' . $member, 'ses_iplock' => '[DISABLED]', 'ses_userid' => $member, 'ses_tstamp' => 1700000000, 'ses_data' => '']);
        }
    }

    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = SudoModeRecording::sessions(parent::observedTables());
        foreach ([
            'be_users' => 'uid, username, password, email, realName, disable, admin, usergroup, deleted, lastlogin, uc, user_settings',
            'be_groups' => 'uid, title, description, hidden, groupMods, deleted',
            'tt_content' => 'uid, header, subheader, header_link, rowDescription, deleted',
            'fe_users' => 'uid, username, password',
            'fe_sessions' => 'ses_id, ses_userid',
        ] as $table => $columns) {
            $order = $table === 'fe_sessions' ? 'ses_id' : 'uid';
            $tables[$table] = $connection->executeQuery('SELECT ' . $columns . ' FROM ' . $table . ' ORDER BY ' . $order)->fetchAllAssociative();
        }
        return $tables;
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $with = static fn(array $step, array $options): array => [$step[0], $step[1], $options + ($step[2] ?? [])];
        $in = static fn(string $session, array $steps): array => array_map(static fn(array $step): array => $with($step, ['session' => $session]), $steps);
        $at = static fn(int $time, array $steps): array => array_map(static fn(array $step): array => $with($step, ['time' => $time]), $steps);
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
            ['GET', $https . '/typo3/module/content/records?token={token:/typo3/module/content/records}&id=1', ['headers' => ['Referer' => $https . '/typo3/main'], 'compare' => false]],
        ];
        $page = static fn(string $path, string $query = '', array $body = []): array => [
            $body === [] ? 'GET' : 'POST',
            $https . $path . '?token={token:' . $path . '}' . ($query !== '' ? '&' . $query : ''),
            ['headers' => ['Referer' => $https . '/typo3/main']] + ($body !== [] ? ['body' => $body] : []),
        ];
        // A form saved with "save and close"
        $save = static fn(string $table, int $uid, array $fields): array => $page(
            '/typo3/record/edit',
            http_build_query(['edit' => [$table => [$uid => 'edit']], 'returnUrl' => '/typo3/module/content/records?id=1']),
            ['data' => [$table => [$uid => $fields]], 'closeDoc' => '0', 'doSave' => '1', '_saveandclosedok' => '1']
        );
        $process = static fn(array $body): array => $page('/typo3/ajax/record/process', '', $body);
        $follow = static fn(string $path): array => ['GET', $https . '{url:' . $path . '}', ['headers' => ['Referer' => $https . '/typo3/main']]];
        $dialog = $follow('/typo3/sudo-mode/module');
        $verify = static fn(string $password, array $more = []): array => ['POST', $https . '{url:/typo3/ajax/sudo-mode/verify}', [
            'headers' => ['Referer' => $https . '/typo3/main'],
            'body' => ['password' => $password] + $more,
        ]];
        $apply = $follow('/typo3/sudo-mode/apply');
        $error = $follow('/typo3/sudo-mode/error');
        $granted = [$verify(self::PASSWORD), $apply];
        $confirm = [$dialog, ...$granted];

        yield 'form of a user' => [[
            ...$start('admin'),
            $save('be_users', 2, ['realName' => 'No confirmation needed']),
            $save('be_users', 2, ['email' => 'changed@example.com', 'realName' => 'Changed']),
            $dialog,
            $verify('wrong'),
            $verify(''),
            $verify(' ' . self::PASSWORD),
            $apply,
            // the claim is used up
            $apply,
            $error,
            // granted for the group of all fields of users and groups
            $save('be_users', 2, ['email' => 'again@example.com']),
            $save('be_groups', 1, ['groupMods' => 'web_layout']),
            $process(['data' => ['be_users' => ['NEW1' => ['pid' => '0', 'username' => 'fresh', 'password' => 'Password.1', 'email' => 'fresh@example.com']]]]),
            // but not for fields of other groups
            $save('tt_content', 1, ['rowDescription' => 'Other group']),
        ]];
        yield 'form of a group' => [[
            ...$start('admin'),
            $save('be_groups', 1, ['description' => 'No confirmation needed']),
            $save('be_groups', 1, ['groupMods' => 'web_layout']),
            ...$confirm,
        ]];
        yield 'without verification' => [[
            ...$start('admin'),
            $save('be_users', 2, ['email' => 'changed@example.com']),
            // applying a claim without the password only asks again
            $dialog,
            $verify('wrong'),
            ['GET', $https . '{url:/typo3/sudo-mode/module}', ['headers' => ['Referer' => $https . '/typo3/main']]],
            $save('be_users', 2, ['email' => 'changed@example.com']),
        ]];
        yield 'ajax' => [[
            ...$start('admin'),
            // records before the guarded one are written
            $process(['data' => ['tt_content' => [1 => ['header' => 'Before']], 'be_users' => [2 => ['email' => 'ajax@example.com']]]]),
            $verify('wrong'),
            ...$granted,
            $process(['data' => ['be_users' => [2 => ['admin' => '1']]]]),
        ]];
        yield 'new user' => [[
            ...$start('admin'),
            $process(['data' => ['be_users' => ['NEW1' => ['pid' => '0', 'username' => 'fresh', 'password' => 'Password.1', 'admin' => '1']]]]),
            ...$granted,
        ]];
        yield 'copy, delete and visibility' => [[
            ...$start('admin'),
            $process(['cmd' => ['be_users' => [2 => ['copy' => '0']]]]),
            ...$granted,
            $process(['cmd' => ['be_groups' => [1 => ['copy' => '0']]]]),
        ]];
        yield 'delete and visibility without confirmation' => [[
            ...$start('admin'),
            ['POST', $https . '/typo3/ajax/record/toggle-visibility?token={token:/typo3/ajax/record/toggle-visibility}', ['body' => ['table' => 'be_users', 'uid' => '2', 'action' => 'hide']]],
            $process(['cmd' => ['be_users' => [2 => ['delete' => '1']]]]),
        ]];
        yield 'contextual form' => [[
            ...$start('admin'),
            $page('/typo3/module/web/layout', 'id=1'),
            $page('/typo3/record/edit/contextual', http_build_query(['edit' => ['tt_content' => [1 => 'edit']]]), ['data' => ['tt_content' => [1 => ['subheader' => 'Contextual']]], 'closeDoc' => '0', 'doSave' => '1', '_savedok' => '1']),
            ...$confirm,
        ]];
        yield 'fields once and with a lifetime' => [[
            ...$start('editor'),
            $save('tt_content', 1, ['subheader' => 'Once']),
            ...$confirm,
            $save('tt_content', 1, ['subheader' => 'Twice']),
            ...$confirm,
            $save('tt_content', 1, ['header_link' => 'https://example.com/']),
            ...$confirm,
            $save('tt_content', 1, ['header_link' => 'https://example.com/again']),
            // the grant is for this record and this field
            $save('tt_content', 2, ['header_link' => 'https://example.com/']),
            $save('tt_content', 1, ['rowDescription' => 'Not granted']),
            // several fields need one confirmation
            $save('tt_content', 3, ['subheader' => 'Both', 'header_link' => 'https://example.com/both']),
            ...$confirm,
        ]];
        yield 'history' => [[
            ...$start('admin'),
            $save('be_users', 2, ['email' => 'history@example.com']),
            ...$confirm,
            $page('/typo3/record/history', 'element=be_users%3A2'),
            ...$at(400, [
                $page('/typo3/record/history', 'element=be_users%3A2&historyEntry=1', ['rollbackFields' => 'be_users:2']),
                ...$confirm,
            ]),
        ]];
        yield 'expiry' => [[
            ...$start('admin'),
            ...$at(0, [$save('be_users', 2, ['email' => 'expiry@example.com'])]),
            // a claim lasts five minutes
            ...$at(300, [$dialog]),
            ...$at(301, [$dialog, $verify(self::PASSWORD), $save('be_users', 2, ['email' => 'expiry@example.com']), ...$confirm]),
            // and so does a grant for a field
            ...$at(601, [$save('be_users', 2, ['email' => 'until@example.com'])]),
            ...$at(602, [$save('be_users', 2, ['email' => 'after@example.com'])]),
        ]];
        yield 'lifetime of the setting' => [[
            ...$start('editor'),
            ...$at(0, [$save('tt_content', 1, ['header_link' => 'https://example.com/']), ...$confirm]),
            ...$at(600, [$save('tt_content', 1, ['header_link' => 'https://example.com/until'])]),
            ...$at(601, [$save('tt_content', 1, ['header_link' => 'https://example.com/after'])]),
        ]];
        yield 'claims of others' => [[
            ...$start('admin'),
            ...$in('admin elsewhere', $start('admin')),
            ...$in('second', $start('second')),
            $save('be_users', 2, ['email' => 'mine@example.com']),
            $dialog,
            // links of the claim in another session of the user and of another user
            $with($dialog, ['session' => 'admin elsewhere', 'links' => '']),
            $with($verify(self::PASSWORD), ['session' => 'admin elsewhere', 'links' => '']),
            $with($verify(self::PASSWORD), ['session' => 'second', 'links' => '']),
            $verify(self::PASSWORD),
            $with($apply, ['session' => 'second', 'links' => '']),
            // the grant belongs to the session
            ...$in('admin elsewhere', [$save('be_users', 2, ['email' => 'theirs@example.com']), $page('/typo3/module/content/records', 'id=9')]),
            ...$in('second', [$save('be_users', 2, ['email' => 'theirs@example.com'])]),
            $apply,
        ]];
        $claim = static fn(string $path, string $query, string $method = 'GET', array $body = []): array => [
            $method,
            $https . $path . '?' . $query,
            ['headers' => ['Referer' => $https . '/typo3/main']] + ($body !== [] ? ['body' => $body] : []),
        ];
        yield 'signed links' => [[
            ...$start('admin'),
            $save('be_users', 2, ['email' => 'signed@example.com']),
            $dialog,
            $verify('wrong'),
            // without claim or hash, with a hash for another action or another claim
            $claim('/typo3/sudo-mode/module', '{query:token:/typo3/sudo-mode/module}'),
            $claim('/typo3/sudo-mode/module', '{query:token,claim:/typo3/sudo-mode/module}'),
            $claim('/typo3/sudo-mode/module', '{query:token:/typo3/sudo-mode/module}&{query:claim,hash:/typo3/ajax/sudo-mode/verify}'),
            $claim('/typo3/sudo-mode/module', '{query:token,hash:/typo3/sudo-mode/module}&claim=' . str_repeat('a', 40)),
            $claim('/typo3/ajax/sudo-mode/verify', '{query:token,claim:/typo3/ajax/sudo-mode/verify}', 'POST', ['password' => self::PASSWORD]),
            $claim('/typo3/ajax/sudo-mode/verify', '{query:token:/typo3/ajax/sudo-mode/verify}&{query:claim,hash:/typo3/sudo-mode/module}', 'POST', ['password' => self::PASSWORD]),
            $claim('/typo3/ajax/sudo-mode/verify', '{query:claim,hash:/typo3/ajax/sudo-mode/verify}', 'POST', ['password' => self::PASSWORD]),
            // the password only counts in the body
            $claim('/typo3/ajax/sudo-mode/verify', '{query:token,claim,hash:/typo3/ajax/sudo-mode/verify}&password=' . self::PASSWORD),
            $claim('/typo3/ajax/sudo-mode/verify', '{query:token,claim,hash:/typo3/ajax/sudo-mode/verify}', 'PUT', ['password' => self::PASSWORD]),
            $verify(self::PASSWORD),
            $claim('/typo3/sudo-mode/apply', '{query:token:/typo3/sudo-mode/apply}&{query:claim,hash:/typo3/sudo-mode/module}'),
            $claim('/typo3/sudo-mode/apply', '{query:claim,hash:/typo3/sudo-mode/apply}'),
            $apply,
        ]];
        yield 'install tool password of a maintainer' => [[
            ...$start('admin'),
            $save('be_users', 2, ['email' => 'maintainer@example.com']),
            $dialog,
            $verify(self::INSTALL_TOOL_PASSWORD),
            $verify(self::PASSWORD, ['useInstallToolPassword' => '1']),
            $verify('', ['useInstallToolPassword' => '1']),
            $verify(self::INSTALL_TOOL_PASSWORD, ['useInstallToolPassword' => '1']),
            $apply,
        ]];
        yield 'install tool password of an editor' => [[
            ...$start('editor'),
            $save('tt_content', 1, ['subheader' => 'Editor']),
            $dialog,
            $process(['data' => ['tt_content' => [1 => ['subheader' => 'Editor']]]]),
            $verify(self::INSTALL_TOOL_PASSWORD, ['useInstallToolPassword' => '1']),
            $verify(self::PASSWORD, ['useInstallToolPassword' => '1']),
        ]];
        // Nothing of these is a failed login in the log, except for the text without a hash to compare with
        yield 'empty passwords' => [[
            ...$start('admin'),
            $save('be_users', 2, ['email' => 'empty@example.com']),
            $dialog,
            $verify(''),
            $verify('   '),
            ['POST', $https . '{url:/typo3/ajax/sudo-mode/verify}', ['headers' => ['Referer' => $https . '/typo3/main'], 'body' => ['other' => 'x']]],
            $with($verify(''), ['sql' => ["UPDATE be_users SET password = '' WHERE uid = 1"]]),
            $verify('   '),
            $verify('', ['useInstallToolPassword' => '1']),
            $verify(self::PASSWORD),
            $save('be_users', 2, ['email' => 'empty@example.com']),
        ]];
        yield 'routes and modules' => [[
            ...$start('admin'),
            $save('be_users', 2, ['email' => 'users@example.com']),
            ...$confirm,
            // the group of the modules is another one
            ...$at(0, [$page('/typo3/module/system/maintenance'), ...$confirm]),
            $with($page('/typo3/module/system/maintenance'), ['ported' => false]),
            $with($page('/typo3/module/system/settings'), ['ported' => false]),
            $save('be_users', 2, ['email' => 'granted@example.com']),
            // shows the messages
            $page('/typo3/module/web/layout', 'id=9'),
            ...$at(900, [$with($page('/typo3/module/system/settings'), ['ported' => false])]),
            ...$at(901, [$page('/typo3/module/system/settings')]),
        ]];
        yield 'module without access' => [[
            ...$start('second'),
            $page('/typo3/module/system/maintenance'),
            // the message about the redirect
            $page('/typo3/module/web/layout', 'id=9'),
            $with($page('/typo3/module/web/layout', 'id=13'), ['sql' => ['UPDATE pages SET deleted = 1 WHERE uid = 13']]),
            $page('/typo3/module/web/layout', 'id=999'),
        ]];
        yield 'module and page without access' => [[
            ...$start('editor'),
            $page('/typo3/module/web/layout', 'id=18'),
            $with($page('/typo3/module/web/layout', 'id=18'), ['sql' => ['UPDATE pages SET perms_groupid = 0 WHERE uid = 18']]),
            $with($page('/typo3/module/web/layout', 'id=18'), ['sql' => ['UPDATE pages SET deleted = 1 WHERE uid = 18']]),
        ]];
        yield 'own password' => [[
            ...$start('admin'),
            ...$in('admin elsewhere', $start('admin')),
            ...$in('editor', $start('editor')),
            // a refused password ends no session
            $process(['data' => ['be_users' => [1 => ['password' => 'short']]]]),
            $process(['data' => ['be_users' => [1 => ['password' => 'Changed.1']]]]),
            ...$in('admin elsewhere', [$page('/typo3/module/content/records', 'id=1')]),
            $verify(self::PASSWORD),
            $apply,
            $verify(self::PASSWORD),
            ...$in('editor', [$page('/typo3/ajax/page/tree/fetchData')]),
        ]];
        yield 'password of others' => [[
            ...$start('admin'),
            ...$in('editor', $start('editor')),
            $process(['data' => ['fe_users' => [1 => ['password' => 'Member.123']]]]),
            $process(['data' => ['be_users' => [2 => ['password' => 'Changed.1']]]]),
            ...$in('editor', [$page('/typo3/module/content/records', 'id=1')]),
            ...$granted,
        ]];
    }
}
