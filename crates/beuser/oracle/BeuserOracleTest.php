<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Beuser;

use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\RustOracle\Backend\BackendModulesOracleTest;
use TYPO3\CMS\RustOracle\Backend\SudoModeRecording;
use TYPO3\CMS\RustOracle\Extbase\ExtbaseRecording;

require_once __DIR__ . '/../../backend/oracle/BackendModulesOracleTest.php';
require_once __DIR__ . '/../../backend/oracle/SudoModeRecording.php';
require_once __DIR__ . '/../../extbase/oracle/ExtbaseRecording.php';

/**
 * Records the modules of EXT:beuser: users, groups, file mounts, sessions and page permissions.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/beuser/oracle/BeuserOracleTest.php
 */
class BeuserOracleTest extends BackendModulesOracleTest
{
    use ExtbaseRecording;

    protected const FIXTURE = '../../../beuser/tests/fixtures/beuser.json';

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust Users',
            'systemMaintainers' => [3],
        ],
    ];

    /** The hashed identifier of a session; sorts before all random ones. */
    private static function session(string $id): string
    {
        return str_repeat('0', 63) . $id;
    }

    protected function setUp(): void
    {
        parent::setUp();
        $this->importCSVDataSet(__DIR__ . '/Fixtures/beuser.csv');
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        foreach ([
            2 => ['perms_userid' => 2, 'perms_groupid' => 4],
            3 => ['perms_groupid' => 0, 'perms_userid' => 0, 'perms_everybody' => 1],
            4 => ['editlock' => 1, 'perms_user' => 17],
            5 => ['perms_userid' => 6, 'perms_groupid' => 99],
            18 => ['perms_userid' => 0, 'perms_groupid' => 0, 'perms_user' => 0, 'perms_group' => 0],
        ] as $uid => $fields) {
            $connection->update('pages', $fields, ['uid' => $uid]);
        }
        foreach (['a' => [2, 100], 'b' => [2, 500], 'c' => [3, 50], 'd' => [12, 200], 'e' => [6, 300], 'f' => [777, 400]] as $id => [$user, $age]) {
            $connection->insert('be_sessions', [
                'ses_id' => self::session($id),
                'ses_iplock' => '192.168.0.' . $user % 200,
                'ses_userid' => $user,
                'ses_tstamp' => time() - $age,
                'ses_data' => '',
            ]);
        }
        $connection->update('be_users', ['uc' => serialize(['recentSwitchedToUsers' => [6, 12, 5, 2]])], ['uid' => 4]);
        // Only administrators see them
        $connection->update('be_users', ['uc' => serialize(['recentSwitchedToUsers' => [1]])], ['uid' => 2]);
        // The recording gives all users a password, this one has none
        $platform = $connection->getDatabasePlatform();
        if ($platform instanceof \Doctrine\DBAL\Platforms\SQLitePlatform) {
            $connection->executeStatement("CREATE TRIGGER no_password AFTER UPDATE OF password ON be_users WHEN NEW.uid = 19 AND NEW.password <> '' BEGIN UPDATE be_users SET password = '' WHERE uid = 19; END");
        } elseif ($platform instanceof \Doctrine\DBAL\Platforms\PostgreSQLPlatform) {
            // The other systems keep the tables between the tests of a class
            $connection->executeStatement("CREATE OR REPLACE FUNCTION no_password() RETURNS trigger AS 'BEGIN IF NEW.uid = 19 THEN NEW.password := ''''; END IF; RETURN NEW; END' LANGUAGE plpgsql");
            $connection->executeStatement('DROP TRIGGER IF EXISTS no_password ON be_users');
            $connection->executeStatement('CREATE TRIGGER no_password BEFORE UPDATE ON be_users FOR EACH ROW EXECUTE PROCEDURE no_password()');
        } else {
            $connection->executeStatement('DROP TRIGGER IF EXISTS no_password');
            $connection->executeStatement("CREATE TRIGGER no_password BEFORE UPDATE ON be_users FOR EACH ROW SET NEW.password = IF(NEW.uid = 19, '', NEW.password)");
        }
        if ($this->dataName() === 'admin pages of a list') {
            for ($number = 1; $number <= 101; $number++) {
                $connection->insert('be_users', ['uid' => 100 + $number, 'username' => sprintf('bulk-%03d', $number)]);
                $connection->insert('be_groups', ['uid' => 100 + $number, 'title' => sprintf('Bulk %03d', $number)]);
                $connection->insert('sys_filemounts', ['uid' => 100 + $number, 'title' => sprintf('Bulk %03d', $number), 'identifier' => '1:/bulk/']);
            }
        }
        foreach (['user_upload/sub', 'bulk'] as $folder) {
            GeneralUtility::mkdir_deep($this->instancePath . '/fileadmin/' . $folder);
            file_put_contents($this->instancePath . '/fileadmin/' . $folder . '/index.html', '');
        }
    }

    /**
     * The bodies of requests that are not compared are only read while recording.
     */
    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $file = __DIR__ . '/../tests/fixtures/' . basename(static::FIXTURE);
        $recording = json_decode((string)file_get_contents($file));
        foreach ($recording->scenarios as $scenario) {
            foreach ($scenario->steps as $step) {
                if (!$step->request->compare) {
                    $step->response->body = '';
                }
            }
        }
        file_put_contents($file, json_encode($recording, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE) . "\n");
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['confVars']['EXTCONF']['extbase'] = $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['extbase'];
        $environment['confVars']['MAIL'] = $GLOBALS['TYPO3_CONF_VARS']['MAIL'];
        $environment['files'] += ['fileadmin/user_upload/sub/index.html' => '', 'fileadmin/bulk/index.html' => ''];
        $environment['persistenceClasses'] = self::persistenceClasses($this->get(PackageManager::class));
        return $environment;
    }

    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = parent::observedTables();
        foreach ([
            'be_users' => 'uid, username, disable, deleted, email, lastlogin, uc, user_settings, password_reset_token',
            'be_groups' => 'uid, hidden, deleted',
            'sys_filemounts' => 'uid, hidden, deleted',
            'pages' => 'uid, title, perms_userid, perms_groupid, perms_user, perms_group, perms_everybody, editlock, tstamp',
            'sys_history' => 'uid, tablename, recuid, actiontype, usertype, userid, originaluserid, history_data, tstamp',
        ] as $table => $columns) {
            $tables[$table] = $connection->executeQuery('SELECT ' . $columns . ' FROM ' . $table . ' ORDER BY uid')->fetchAllAssociative();
        }
        return SudoModeRecording::sessions($tables);
    }

    /** The scenarios of `SwitchUserOracleTest`. */
    protected const SWITCHES = '/switch|recent|maintainer|editor/';

    public static function scenarios(): \Generator
    {
        foreach (self::allScenarios() as $name => $scenario) {
            if (preg_match(self::SWITCHES, $name) !== 1) {
                yield $name => $scenario;
            }
        }
    }

    protected static function allScenarios(): \Generator
    {
        $https = 'https://localhost';
        $referer = ['headers' => ['Referer' => $https . '/typo3/main']];
        $main = ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login']]];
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
            array_replace_recursive($main, [2 => ['compare' => false]]),
        ];
        $request = static fn(string $path, string $query = '', ?array $body = null): array => [
            $body === null ? 'GET' : 'POST',
            $https . $path . '?token={token:' . $path . '}' . ($query !== '' ? '&' . $query : ''),
            $referer + ($body !== null ? ['body' => $body] : []),
        ];
        $users = static fn(string $action = '', string $query = '', ?array $body = null): array => $request(
            '/typo3/module/users/management',
            ($action !== '' ? 'controller=BackendUser&action=' . $action : '') . ($query !== '' ? '&' . $query : ''),
            $body
        );
        $form = static fn(string $action, array $fields): array => $users($action, '', $fields + [
            '__referrer' => array_map(
                static fn(string $name): string => '{field:__referrer[' . $name . ']}',
                ['@extension' => '@extension', '@controller' => '@controller', '@action' => '@action', 'arguments' => 'arguments', '@request' => '@request']
            ),
            '__trustedProperties' => '{field:__trustedProperties}',
        ]);
        $demand = static fn(array $demand): array => $form('list', ['demand' => $demand + [
            'userName' => '', 'userType' => '0', 'status' => '0', 'logins' => '0', 'backendUserGroup' => '0',
        ], 'operation' => 'filter']);
        $switch = static fn(mixed $target): array => $request('/typo3/ajax/switch/user', '', ['targetUser' => $target]);
        $exit = $request('/typo3/ajax/switch/user/exit', '', []);
        $permissions = static fn(string $query = '', ?array $body = null): array => $request('/typo3/module/users/permissions', $query, $body);
        $ajax = static fn(array $body): array => $request('/typo3/ajax/users/access/permissions', '', $body);
        $without = static fn(array $step, string $token = ''): array => array_replace($step, [1 => preg_replace('/token=\\{[^}]*\\}/', 'token=' . $token, $step[1])]);

        yield 'admin users' => [[
            ...$start('admin'),
            $users(),
            $users('list'),
            $demand(['userName' => 'ADMIN']),
            $users(),
            $demand(['userName' => '3']),
            $demand(['userName' => '_two%']),
            $demand(['userType' => '1']),
            $demand(['userType' => '2', 'status' => '1']),
            $demand(['status' => '2']),
            $demand(['logins' => '1']),
            $demand(['logins' => '2']),
            $demand(['logins' => '3']),
            $demand(['backendUserGroup' => '1']),
            $demand(['backendUserGroup' => '2']),
            $demand(['backendUserGroup' => '4', 'userName' => 'nested']),
            $demand(['userName' => 'nobody <b>']),
            $form('list', ['demand' => ['userName' => 'admin'], 'operation' => 'reset-filters']),
            $demand(['userType' => 'x']),
            $users('list', '', ['demand' => ['userName' => 'admin']]),
            $users('list', 'demand%5BuserName%5D=admin'),
            $form('list', ['demand' => ['userName' => 'admin', 'uid' => '1']]),
            $users('list', 'currentPage=0'),
            $users('list', 'currentPage=99'),
            $users('list', 'currentPage=x'),
            $users('unknown'),
            $users('processRequest'),
        ]];
        yield 'admin details' => [[
            ...$start('admin'),
            $users(),
            $request('/typo3/module/users/management/BackendUser/show', 'uid=12'),
            ...array_map(static fn(int $uid): array => $users('show', 'uid=' . $uid), [1, 2, 4, 5, 6, 8, 9, 10, 11, 999, -1]),
            $users('show'),
            $users('show', 'uid=x'),
            $users('groups'),
            $request('/typo3/module/users/management/BackendUser/showGroup', 'uid=4'),
            ...array_map(static fn(int $uid): array => $users('showGroup', 'uid=' . $uid), [1, 2, 3, 5, 6, 999]),
            $users('showGroup'),
            $users(),
            $form('groups', ['userGroupDto' => ['title' => 'base'], 'operation' => 'filter']),
            $form('groups', ['userGroupDto' => ['title' => '3'], 'operation' => 'filter']),
            $users('groups'),
            $form('groups', ['userGroupDto' => ['title' => '%'], 'operation' => 'filter']),
            $form('groups', ['userGroupDto' => ['title' => 'x'], 'operation' => 'reset-filters']),
            $users('groups', '', ['userGroupDto' => ['title' => 'x']]),
            $users('filemounts'),
            $users(),
            $users('filemounts', 'currentPage=2'),
        ]];
        yield 'admin compares' => [[
            ...$start('admin'),
            $users('compare'),
            $users('compareGroups'),
            $users('list'),
            $users('addToCompareList', '', ['uid' => '12']),
            $users('addToCompareList', '', ['uid' => '1']),
            $users('addToCompareList', '', ['uid' => '6']),
            $users('addToCompareList', '', ['uid' => '999']),
            $users('addToCompareList', 'uid=2'),
            $without($users('addToCompareList', '', ['uid' => '2'])),
            $users('addToCompareList', '', []),
            $users('addToCompareList', '', ['uid' => 'x']),
            $users('list'),
            $users('compare'),
            $users('removeFromCompareList', 'uid=12'),
            $users('removeFromCompareList', '', ['uid' => '12', 'redirectToCompare' => '1']),
            $users('compare'),
            $users('removeFromCompareList', '', ['uid' => '1']),
            $users('removeAllFromCompareList'),
            $users('removeAllFromCompareList', '', []),
            $users('list'),
            $users('addGroupToCompareList', 'uid=2'),
            $users('addGroupToCompareList', '', ['uid' => '2']),
            $users('addGroupToCompareList', '', ['uid' => '4']),
            $users('addGroupToCompareList', '', ['uid' => '6']),
            $users('groups'),
            $users('compareGroups'),
            $users('removeGroupFromCompareList', 'uid=2'),
            $users('removeGroupFromCompareList', '', ['uid' => '2', 'redirectToCompare' => '1']),
            $users('removeGroupFromCompareList', '', ['uid' => '4']),
            $users('compareGroups'),
            $users('removeAllGroupsFromCompareList'),
            $users('removeAllGroupsFromCompareList', '', []),
            $users('compareGroups'),
        ]];
        yield 'admin pages of a list' => [[
            ...$start('admin'),
            $users('list'),
            $users('list', 'currentPage=2'),
            $users('list', 'currentPage=3'),
            $users('groups', 'currentPage=2'),
            $users('filemounts', 'currentPage=3'),
        ]];
        yield 'admin sessions' => [[
            ...$start('admin'),
            $users('online'),
            $users(),
            $users('terminateBackendUserSession', 'sessionId=' . self::session('a')),
            $without($users('terminateBackendUserSession', '', ['sessionId' => self::session('a')])),
            $without($users('terminateBackendUserSession', '', ['sessionId' => self::session('a')]), str_repeat('0', 64)),
            $users('terminateBackendUserSession', '', []),
            $users('terminateBackendUserSession', '', ['sessionId' => self::session('a')]),
            $users('online'),
            $users('terminateBackendUserSession', '', ['sessionId' => str_repeat('0', 64)]),
            $users('terminateBackendUserSession', '', ['sessionId' => self::session('c')]),
            $users('online'),
        ]];
        yield 'admin without password reset' => [[
            ...$start('admin'),
            $users('list'),
            $users('initiatePasswordReset', 'user=2'),
            $without($users('initiatePasswordReset', '', ['user' => '2'])),
            $users('initiatePasswordReset', '', ['user' => '2']),
            $users('list'),
        ], ['admin' => "options.passwordReset = 0\noptions.enableBookmarks = 0\noptions.enableShortcuts = 0"]];
        yield 'admin resets refused' => [[
            ...$start('admin'),
            $users('list'),
            ...array_map(static fn(int $uid): array => $users('initiatePasswordReset', '', ['user' => (string)$uid]), [1, 5, 6, 7, 8, 11, 17, 18, 19, 20, 999]),
            $users('list'),
        ]];
        yield 'admin switches to the editor and back' => [[
            ...$start('admin'),
            $users('list'),
            $permissions('depth=2&id=1'),
            $without($switch('2')),
            $without($switch('2'), str_repeat('0', 64)),
            array_replace($switch('2'), [0 => 'GET']),
            $switch('2'),
            $main,
            $switch('4'),
            $switch('1'),
            $users(),
            $users('list'),
            $users('terminateBackendUserSession', '', ['sessionId' => self::session('c')]),
            $users('addToCompareList', '', ['uid' => '1']),
            $permissions('id=1'),
            $permissions('id=1&action=update', ['data' => ['pages' => ['1' => ['perms_everybody' => '31']]]]),
            $ajax(['page' => '1', 'who' => 'everybody', 'mode' => 'add', 'bits' => '1', 'permissions' => '0']),
            $without($exit),
            array_replace($exit, [0 => 'GET']),
            $exit,
            $main,
            $exit,
            $users('list'),
            $permissions(),
        ]];
        yield 'admin switches to administrators' => [[
            ...$start('admin'),
            $users('list'),
            $switch('4'),
            $main,
            $users('list'),
            $switch('2'),
            $exit,
            $main,
            $users('list'),
            $switch('3'),
            $main,
            $users('list'),
            $exit,
            $switch('12'),
            $exit,
            $switch('11'),
            $exit,
            $switch('4'),
            $exit,
            $main,
        ]];
        yield 'admin switches to nobody' => [[
            ...$start('admin'),
            $users('list'),
            ...array_map($switch, ['1', '5', '6', '7', '8', '999', '0', '-2', 'x', '']),
            $request('/typo3/ajax/switch/user', '', []),
            $request('/typo3/ajax/switch/user', 'targetUser=2', []),
            $exit,
            $users('list'),
        ]];
        // The links of the lists; the form that deletes a user sends its command as a name
        $commit = static fn(string $query, ?array $body = null): array => $request('/typo3/record/commit', $query . '&redirect=/typo3/module/users/management', $body);
        yield 'admin enables, disables and deletes' => [[
            ...$start('admin'),
            $users('list'),
            $commit('data%5Bbe_users%5D%5B5%5D%5Bdisable%5D=0'),
            $commit('data%5Bbe_users%5D%5B2%5D%5Bdisable%5D=1'),
            $commit('data%5Bbe_users%5D%5B1%5D%5Bdisable%5D=1'),
            $commit('', ['cmd' => ['be_users' => ['12' => ['delete' => '1']]]]),
            $users('groups'),
            $commit('data%5Bbe_groups%5D%5B3%5D%5Bhidden%5D=1'),
            $commit('', ['cmd' => ['be_groups' => ['2' => ['delete' => '1']]]]),
            $users('filemounts'),
            $commit('data%5Bsys_filemounts%5D%5B2%5D%5Bhidden%5D=0'),
            $commit('cmd%5Bsys_filemounts%5D%5B3%5D%5Bdelete%5D=1'),
            $users('filemounts'),
            $users('list'),
        ]];
        // The confirmation with a password belongs to the session, which the other user continues
        $follow = static fn(string $path): array => ['GET', $https . '{url:' . $path . '}', $referer];
        $verify = static fn(string $password): array => ['POST', $https . '{url:/typo3/ajax/sudo-mode/verify}', $referer + ['body' => ['password' => $password]]];
        $email = static fn(int $uid, string $email): array => $commit('', ['data' => ['be_users' => [$uid => ['email' => $email]]]]);
        yield 'admin confirms and switches' => [[
            ...$start('admin'),
            $users('list'),
            $email(12, 'one@example.com'),
            $follow('/typo3/sudo-mode/module'),
            $verify(self::PASSWORD),
            $follow('/typo3/sudo-mode/apply'),
            $switch('4'),
            $email(12, 'two@example.com'),
            $exit,
            $email(12, 'three@example.com'),
        ]];
        yield 'admin switches and confirms' => [[
            ...$start('admin'),
            $users('list'),
            $switch('4'),
            $email(12, 'one@example.com'),
            $follow('/typo3/sudo-mode/module'),
            $verify('wrong'),
            $verify(self::PASSWORD),
            $follow('/typo3/sudo-mode/apply'),
            $exit,
            $email(12, 'two@example.com'),
        ]];
        yield 'maintainer' => [[
            ...$start('maintainer'),
            $main,
            $users('list'),
            $switch('1'),
            $main,
            $users('list'),
            $exit,
            $main,
        ]];
        yield 'some recent users are gone' => [[...$start('second-admin'), $main, $switch('1'), $exit, $main]];
        yield 'editor' => [[
            ...$start('editor'),
            $main,
            $switch('1'),
            $switch('11'),
            $switch('2'),
            $exit,
            $ajax(['page' => '1', 'who' => 'everybody', 'mode' => 'add', 'bits' => '1', 'permissions' => '0']),
            $ajax(['page' => '2', 'action' => 'change_owner', 'newOwnerUid' => '2']),
            $users('list'),
            $permissions('id=1'),
            $permissions('id=1&action=update', ['data' => ['pages' => ['1' => ['perms_everybody' => '31']]]]),
        ]];
        yield 'admin permissions' => [[
            ...$start('admin'),
            $permissions(),
            $permissions('id=1'),
            $permissions('id=1&depth=1'),
            $permissions('id=1&depth=4'),
            $permissions('id=0&depth=2'),
            $permissions('id=6'),
            $permissions('id=999'),
            $permissions('id=x&depth=x'),
            $permissions('id=2&depth=99&action=unknown'),
            $permissions('id=1&action=edit&returnUrl=/typo3/module/users/permissions%3Fid%3D1'),
            $permissions('id=2&action=edit&returnUrl=https://example.com/'),
            $permissions('id=5&action=edit'),
            $permissions('id=18&action=edit'),
            $permissions('id=0&action=edit'),
            $permissions('', ['id' => '3', 'depth' => '3', 'action' => 'edit']),
        ]];
        $data = static fn(array $pages, array $mirror = []): array => ['data' => ['pages' => $pages], 'mirror' => ['pages' => $mirror], 'returnUrl' => '/typo3/module/users/permissions?id=1'];
        $update = static fn(array $body): array => $permissions('id=1&action=update', $body);
        yield 'admin updates permissions' => [[
            ...$start('admin'),
            $permissions('id=1&depth=10'),
            $without($update($data(['1' => ['perms_everybody' => '31']]))),
            $permissions('id=1&action=update&data%5Bpages%5D%5B1%5D%5Bperms_everybody%5D=31&returnUrl=/typo3/main'),
            $update($data(['1' => ['perms_userid' => '2', 'perms_groupid' => '4', 'perms_user' => '31', 'perms_group' => '1', 'perms_everybody' => '0']])),
            $update($data(['1' => ['perms_userid' => '-1', 'perms_groupid' => '-1', 'perms_everybody' => '3']])),
            $update($data(['1' => ['perms_userid' => '0', 'perms_groupid' => '0', 'perms_everybody' => '1']], ['1' => '14,18,x,999'])),
            $update($data(['4' => ['perms_user' => '31']])),
            $update($data(['999' => ['perms_user' => '31']])),
            $update($data(['2' => ['title' => 'Changed title', 'perms_everybody' => '99']])),
            $update([]),
            $update(['data' => 'x', 'returnUrl' => 'https://example.com/']),
            $permissions('id=1&depth=2'),
        ]];
        $bits = static fn(string $who, string $mode, int $bits, int $permissions, string $page = '1'): array => $ajax([
            'page' => $page, 'who' => $who, 'mode' => $mode, 'bits' => (string)$bits, 'permissions' => (string)$permissions,
        ]);
        yield 'admin permissions in the list' => [[
            ...$start('admin'),
            $permissions('id=1&depth=10'),
            $bits('everybody', 'add', 1, 0),
            $bits('everybody', 'delete', 1, 1),
            $bits('group', 'add', 4, 27),
            $bits('user', 'delete', 16, 31, '2'),
            $bits('unknown<', 'add', 4, 27),
            $bits('user', 'add', 4, 27, '999'),
            $bits('user', 'delete', 31, 0),
            $ajax(['page' => '2', 'action' => 'show_change_owner_selector', 'ownerUid' => '2', 'username' => 'editor']),
            $ajax(['page' => '5', 'action' => 'show_change_owner_selector', 'ownerUid' => '6', 'username' => '<deleted>']),
            $ajax(['page' => '2', 'action' => 'show_change_group_selector', 'groupUid' => '4', 'groupname' => 'Nested']),
            $ajax(['page' => '5', 'action' => 'show_change_group_selector', 'groupUid' => '99']),
            $ajax(['page' => '2', 'action' => 'change_owner', 'newOwnerUid' => '12']),
            $ajax(['page' => '2', 'action' => 'change_owner', 'newOwnerUid' => '0']),
            $ajax(['page' => '2', 'action' => 'change_owner', 'newOwnerUid' => '999']),
            $ajax(['page' => '2', 'action' => 'change_owner', 'newOwnerUid' => '-1']),
            $ajax(['page' => '2', 'action' => 'change_group', 'newGroupUid' => '2']),
            $ajax(['page' => '2', 'action' => 'change_group', 'newGroupUid' => '0']),
            $ajax(['page' => '2', 'action' => 'change_group', 'newGroupUid' => '-1']),
            $ajax(['page' => '2', 'action' => 'toggle_edit_lock', 'editLockState' => '0']),
            $ajax(['page' => '2', 'action' => 'toggle_edit_lock', 'editLockState' => '1']),
            $ajax(['page' => '0', 'action' => 'toggle_edit_lock']),
            $ajax(['page' => '-1', 'action' => 'toggle_edit_lock']),
            $ajax([]),
            $without($bits('everybody', 'add', 1, 0)),
            $without($bits('everybody', 'add', 1, 0), str_repeat('0', 64)),
            array_replace($bits('everybody', 'add', 1, 0), [0 => 'GET']),
            $request('/typo3/ajax/users/access/permissions', 'page=1&who=everybody&permissions=31'),
        ]];
    }
}
