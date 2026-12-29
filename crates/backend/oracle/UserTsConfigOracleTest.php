<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use Psr\Log\LogLevel;
use TYPO3\CMS\Core\TypoScript\IncludeTree\Visitor\IncludeTreeConditionMatcherVisitor;
use TYPO3\CMS\RustOracleTsconfig\ConditionLog;

require_once __DIR__ . '/BackendModulesOracleTest.php';
foreach (glob(__DIR__ . '/Extensions/rust_oracle_tsconfig/Classes/*.php') as $file) {
    require_once $file;
}

/**
 * Records the user TSconfig of an administrator and an editor: conditions of every kind, also broken
 * ones and those that need a page, a site or a request, imports, the included files of users and
 * groups, nested groups and their order, and what it decides about rights and the login. Every
 * answer has the messages the conditions logged.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/UserTsConfigOracleTest.php
 */
final class UserTsConfigOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'user-tsconfig.json';

    protected array $testExtensionsToLoad = ['crates/backend/oracle/Extensions/rust_oracle_tsconfig'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust Modules',
            'devIPmask' => '127.0.0.1',
            'features' => ['oracle.on' => true, 'oracle.off' => false],
        ],
        // Gone in TYPO3 14
        'BE' => ['defaultUserTSconfig' => 'oracle.default = 1'],
        'LOG' => ['TYPO3' => ['CMS' => ['Core' => ['TypoScript' => ['IncludeTree' => ['Visitor' => ['IncludeTreeConditionMatcherVisitor' => [
            'writerConfiguration' => [LogLevel::NOTICE => [ConditionLog::class => []]],
        ]]]]]]]],
    ];

    private const URL = 'https://localhost/typo3/tsconfig/user';

    private const CONDITIONS = [
        // The user
        'backend.user.isAdmin',
        'not backend.user.isAdmin',
        '!backend.user.isAdmin',
        'backend.user.isLoggedIn',
        'backend.user.userId == 1',
        'backend.user.userId == "2"',
        'backend.user.userId in [2, 3]',
        'backend.user.unknown',
        'backend.user.userGroupList == ""',
        'backend.user.userGroupList == "1"',
        // Groups
        '1 in backend.user.userGroupIds',
        '"1" in backend.user.userGroupIds',
        'like(","~backend.user.userGroupList~",", "*,1,*")',
        'usergroup("1")',
        'loginUser("*")',
        'context.getPropertyFromAspect("backend.user", "isAdmin")',
        'context.getPropertyFromAspect("backend.user", "username") == "editor"',
        'context.getPropertyFromAspect("backend.user", "groupNames") == []',
        'context.getPropertyFromAspect("backend.user", "groupNames") == ["Editors"]',
        'context.getPropertyFromAspect("backend.user", "none")',
        'context.getPropertyFromAspect("none", "id")',
        'context.getPropertyFromAspect("none", "id", 5) == 5',
        'context.getAspect("workspace").isLive()',
        'frontend.user.isLoggedIn',
        'frontend.user.userId == 0',
        'frontend.user.userGroupList == "0,-1"',
        'frontend.user.userGroupList == ""',
        'workspace.workspaceId == 0',
        'workspace.isLive && not workspace.isOffline',
        // Pages: there is none
        'page["uid"] == 1',
        'page["uid"] == null',
        'page == []',
        'page.uid == 1',
        'traverse(page, "uid") == 1',
        'pageId == 1',
        'tree.level == -1',
        'tree.level > 0',
        '1 in tree.rootLineIds',
        '1 in tree.rootLineParentIds',
        'tree.rootLine == []',
        'tree.pagelayout == null',
        'tree.pagelayout == "default"',
        // Sites and requests: there is none, either
        'site("identifier") == "modules"',
        'site("rootPageId") == 1',
        'site("rootPageId") == null',
        'site("unknown")',
        'siteLanguage("languageId") == 0',
        'siteLanguage("locale") == null',
        'locale().getName() == "en-US"',
        'request',
        'request.getQueryParams()["id"] == "1"',
        'request.getQueryParams() == []',
        'request && request.getQueryParams()["id"] == 1',
        'traverse(request.getQueryParams(), "id") == 1',
        'traverse(request.getParsedBody(), "a/b") == ""',
        'request.getNormalizedParams().isHttps()',
        'request.getNormalizedParams()?.isHttps()',
        'request.getPageArguments()?.get("a") == 1',
        'request.getCookieParams() == []',
        'request.unknown()',
        'session("a|b") == 1',
        'ip("127.0.0.1")',
        'ip("*")',
        'ip("devIP")',
        // Time
        'date("Y") == "2024"',
        'date("Y") == 2024',
        'date("H") >= 8 && date("H") < 18',
        'date("N") in [6, 7]',
        'date("d.m.Y H:i:s") == "05.12.2024 12:34:56"',
        'date.getDateTime().format("U") == "1733402096"',
        'date.get("timestamp") > 1733402095',
        // The installation
        'applicationContext == "Testing"',
        'applicationContext == "Production"',
        'like(applicationContext, "Test*")',
        'applicationContext matches "/^(Testing|Development)/"',
        'typo3.branch == "14.3"',
        'like(typo3.version, "14.*")',
        'typo3.devIpMask == "127.0.0.1"',
        'compatVersion("14.3")',
        'compatVersion("14.3.99")',
        'compatVersion("99")',
        'compatVersion(14)',
        'feature("oracle.on")',
        'feature("oracle.off")',
        'feature("oracle.none")',
        'getenv("RUST_ORACLE_MISSING")',
        'getenv("RUST_ORACLE_MISSING") == false',
        // Values
        '1',
        '0',
        'true',
        'false',
        'null',
        '"0"',
        '"text"',
        '[]',
        '{"a": 1}["a"] == 1',
        '1 == 1.0',
        '"a" < "b"',
        '5 % 2 == 1',
        '1 ? true : false',
        'null ?? true',
        '(1 == 1) || foo()',
        '(1 == 2) && foo()',
        // Nobody knows these
        'foo()',
        'not foo()',
        'foo() || backend.user.isAdmin',
        'foo',
        'not foo',
        'foo.bar',
        'backend.unknown.isAdmin',
        'backend.user.isAdmin()',
        'GP("id") == 1',
        'userFunc("a")',
        // Broken
        '',
        ' ',
        'backend.user.isAdmin &&',
        '&& backend.user.isAdmin',
        'backend.user.isAdmin backend.user.isAdmin',
        '(backend.user.isAdmin',
        'backend.user.isAdmin)',
        '"open',
        "'open",
        'a = b',
        '1 === ',
        '$foo',
        '{$constant}',
        '{$constant} == 1',
        '"{$constant}" == "1"',
        'date("Y"',
        'date()',
        'like("a")',
        'like("a", ["b"])',
        'traverse("a", "b")',
        'traverse(["a"], "0") == "a"',
        '1 % 0',
        '1 / 0',
        '"a" matches "/("',
        '"a" + 1',
        'constant("PHP_VERSION")',
        'constant("NOT_THERE")',
        'enum("A::B")',
        '[1, 2][0] == 1',
        'max(1, 2) == 2',
        'ELSE',
        'end',
    ];

    /** What only PHP knows: the port says so instead of taking it for undefined */
    private const NOT_PORTED = ['constant("PHP_VERSION")', 'enum("A::B")'];

    /** TSconfig of the user as a whole, for what is more than one condition */
    private static function sources(): array
    {
        $body = static fn(string ...$lines): string => implode("\n", $lines);
        return [
            'nothing' => '',
            'zero' => '0',
            'space' => "  \n\t ",
            'a comment' => "# oracle.a = 1\n/* [backend.user.isAdmin]\n*/\n// @import",
            'plain' => $body('oracle.a = 1', 'oracle.b {', '  c = 2', '}'),
            'constant' => 'oracle.a = {$constant}',
            'not closed' => $body('[backend.user.isLoggedIn]', 'oracle.a = 1'),
            'closed twice' => $body('[backend.user.isLoggedIn]', 'oracle.a = 1', '[end]', '[end]', 'oracle.b = 1'),
            'else twice' => $body('[backend.user.isAdmin]', 'oracle.a = 1', '[else]', 'oracle.a = 2', '[else]', 'oracle.a = 3', '[end]'),
            'else without if' => $body('[else]', 'oracle.a = 1', '[end]', 'oracle.b = 1'),
            'upper case' => $body('[backend.user.isAdmin]', 'oracle.a = 1', '[ELSE]', 'oracle.a = 2', '[END]', '[GLOBAL]', 'oracle.b = 1'),
            'one after the other' => $body('[backend.user.isAdmin]', 'oracle.a = 1', '[backend.user.isLoggedIn]', 'oracle.b = 1', '[foo()]', 'oracle.c = 1', '[end]', 'oracle.d = 1'),
            'in a block' => $body('oracle {', '  a = 1', '  [backend.user.isLoggedIn]', '  b = 1', '}', '[end]', 'oracle.c = 1'),
            'brackets' => $body('oracle.a (', '[backend.user.isAdmin]', ')', 'oracle.b = [backend.user.isAdmin]'),
            'nothing between' => $body('[backend.user.isAdmin][backend.user.isLoggedIn]', 'oracle.a = 1', '[end]'),
            'text behind' => $body('[backend.user.isLoggedIn] oracle.a = 1', 'oracle.b = 1', '[end]'),
            'not closed bracket' => $body('[backend.user.isLoggedIn', 'oracle.a = 1', '[end]', 'oracle.b = 1'),
            'the same twice' => $body('[foo()]', 'oracle.a = 1', '[end]', '[foo()]', 'oracle.b = 1', '[end]'),
            'operators' => $body('oracle.a = 1', '[backend.user.isLoggedIn]', 'oracle.a := addToList(2)', 'oracle.b < oracle.a', 'oracle.a >', '[end]'),
            'import' => "@import 'EXT:rust_oracle_tsconfig/Configuration/TsConfig/Second.tsconfig'",
            'import without quotes' => '@import EXT:rust_oracle_tsconfig/Configuration/TsConfig/Second.tsconfig',
            'import without extension' => "@import 'EXT:rust_oracle_tsconfig/Configuration/TsConfig/Second'",
            'import of a directory' => "@import 'EXT:rust_oracle_tsconfig/Configuration/TsConfig/Many/'",
            'import with a wildcard' => "@import 'EXT:rust_oracle_tsconfig/Configuration/TsConfig/Many/*.tsconfig'",
            'import of nothing' => "@import 'EXT:rust_oracle_tsconfig/Configuration/TsConfig/Missing.tsconfig'\noracle.a = 1",
            'import of another extension' => "@import 'EXT:not_there/a.tsconfig'\noracle.a = 1",
            'import of another type' => "@import 'EXT:rust_oracle_tsconfig/Configuration/TsConfig/Many/c.txt'\noracle.a = 1",
            'import from above' => "@import 'EXT:rust_oracle_tsconfig/../../../../etc/passwd'\noracle.a = 1",
            'import relative' => "@import './Second.tsconfig'\noracle.a = 1",
            'import in a condition' => $body('[backend.user.isAdmin]', "@import 'EXT:rust_oracle_tsconfig/Configuration/TsConfig/Second.tsconfig'", '[else]', "@import 'EXT:rust_oracle_tsconfig/Configuration/TsConfig/Many/'", '[end]'),
            'old include' => '<INCLUDE_TYPOSCRIPT: source="FILE:EXT:rust_oracle_tsconfig/Configuration/TsConfig/Second.tsconfig">' . "\noracle.a = 1",
        ];
    }

    /** Sets fields of a record before a request */
    private static function set(string $table, int $uid, array $fields): string
    {
        $values = [];
        foreach ($fields as $field => $value) {
            $values[] = $field . ' = ' . (is_int($value) ? $value : "'" . str_replace("'", "''", $value) . "'");
        }
        return 'UPDATE ' . $table . ' SET ' . implode(', ', $values) . ' WHERE uid = ' . $uid;
    }

    public static function scenarios(): \Generator
    {
        $login = static fn(string $username): array => [
            ['GET', 'https://localhost/typo3/login', ['compare' => false]],
            ['POST', 'https://localhost/typo3/login?loginProvider=1433416747', ['body' => [
                'login_status' => 'login',
                'username' => $username,
                'p_field' => '',
                'userident' => self::PASSWORD,
                'loginRefresh' => '',
                '__RequestToken' => '{requestToken}',
                'commandLI' => '',
            ], 'compare' => false]],
        ];
        $show = static fn(array $sql = [], string $query = '', array $options = []): array
            => ['GET', self::URL . $query, $options + ($sql !== [] ? ['sql' => $sql] : [])];
        $user = static fn(int $uid, string $tsConfig): string => self::set('be_users', $uid, ['TSconfig' => $tsConfig]);
        $wrapped = static fn(string $condition): string => '[' . $condition . "]\noracle.a = then\n[else]\noracle.a = else\n[end]\noracle.b = 1";
        $include = 'EXT:rust_oracle_tsconfig/Configuration/TsConfig/';

        foreach (['admin' => 1, 'editor' => 2] as $name => $uid) {
            yield $name . ', conditions' => [[
                ...$login($name),
                ...array_map(static fn(string $condition): array => $show([$user($uid, $wrapped($condition))], '', ['at' => 1733402096] + (in_array($condition, self::NOT_PORTED, true) ? ['ported' => false] : [])), self::CONDITIONS),
            ]];
            yield $name . ', sources' => [[
                ...$login($name),
                $show([], '?all=1'),
                ...array_values(array_map(static fn(string $source): array => $show([$user($uid, $source)]), self::sources())),
            ]];
            yield $name . ', included files' => [[
                ...$login($name),
                ...array_map(static fn(string $files): array => $show([self::set('be_users', $uid, ['TSconfig' => 'oracle.user = 1', 'tsconfig_includes' => $files])]), [
                    $include . 'Include.tsconfig',
                    $include . 'Include.tsconfig, ' . $include . 'Second.tsconfig,',
                    $include . 'Second.tsconfig,' . $include . 'Imported.tsconfig',
                    $include . 'Missing.tsconfig,' . $include . 'Second.tsconfig',
                    $include . '../../Resources/outside.tsconfig',
                    $include . '../../../rust_oracle_tsconfig/Resources/outside.tsconfig',
                    'EXT:rust_oracle_tsconfig/../../../../etc/passwd',
                    'EXT:not_there/a.tsconfig',
                    'EXT:rust_oracle_tsconfig/',
                    'fileadmin/a.tsconfig',
                    '/etc/passwd',
                    ' ',
                    '0',
                    $include . 'Many/c.txt',
                ]),
            ]];
        }

        // 1 has 2 below it, which has 3, and 4 has 2, too: a group counts at its last place
        $group = static fn(int $uid, string $title, string $subgroups, string $tsConfig, string $includes = ''): array => [
            'DELETE FROM be_groups WHERE uid = ' . $uid,
            "INSERT INTO be_groups (uid, pid, title, subgroup) VALUES ($uid, 0, '$title', '$subgroups')",
            self::set('be_groups', $uid, ['TSconfig' => $tsConfig, 'tsconfig_includes' => $includes]),
        ];
        $own = static fn(int $uid): string => "oracle.last = $uid\noracle.group$uid = 1\n[$uid in backend.user.userGroupIds]\noracle.member$uid = 1\n[end]\n[like(\",\"~backend.user.userGroupList~\",\", \"*,2,*\")]\noracle.two := addToList($uid)\n[end]";
        $groups = [
            self::set('be_groups', 1, ['subgroup' => '2', 'TSconfig' => $own(1)]),
            ...$group(2, 'Two', '3', $own(2), $include . 'Include.tsconfig'),
            ...$group(3, 'Three', '', $own(3)),
            ...$group(4, 'Four', '2', $own(4) . "\n[foo()]\noracle.unknown = 1\n[end]"),
            ...$group(5, 'Five', '5', "[backend.user.isAdmin]\noracle.last = five\n[end]"),
        ];
        foreach (['admin' => 1, 'editor' => 2] as $name => $uid) {
            yield $name . ', groups' => [[
                ...$login($name),
                $show([...$groups, self::set('be_users', $uid, ['usergroup' => '1'])], '?all=1'),
                ...array_map(static fn(string $list): array => $show([self::set('be_users', $uid, ['usergroup' => $list])]), [
                    '', '4', '1,4', '4,1', '3,1', '5', '2,5,3', '99', '1,99,4',
                ]),
                $show([self::set('be_groups', 2, ['hidden' => 1]), self::set('be_users', $uid, ['usergroup' => '1,4'])]),
                $show([self::set('be_groups', 2, ['hidden' => 0, 'deleted' => 1])]),
                $show([self::set('be_groups', 2, ['deleted' => 0]), $user($uid, "oracle.last = user\n[2 in backend.user.userGroupIds && backend.user.userId > 0]\noracle.last = user in two\n[end]")]),
            ]];
        }

        // What the TSconfig decides: nobody gets a right from a condition nobody can read
        $rights = static fn(string $condition): string => implode("\n", [
            '[' . $condition . ']',
            'permissions.file.default {',
            '  recursivedeleteFolder = 1',
            '  addFile = 0',
            '}',
            'setup.override.titleLen = 77',
            '[end]',
        ]);
        foreach (['admin' => 1, 'editor' => 2] as $name => $uid) {
            yield $name . ', rights' => [[
                ...$login($name),
                ...array_map(static fn(string $condition): array => $show([$user($uid, $rights($condition))]), [
                    'backend.user.isLoggedIn', 'backend.user.isAdmin', 'foo()', 'backend.user.isLoggedIn &&', 'site("identifier") == "modules"',
                ]),
                $show([$user($uid, "[backend.user.isAdmin]\noptions.dontMountAdminMounts = 1\n[end]")]),
                $show([$user($uid, "[foo()]\noptions.dontMountAdminMounts = 1\n[end]")]),
                // The original takes the other branch of a condition it cannot read
                $show([$user($uid, "[foo()]\npermissions.file.default.addFile = 0\n[else]\npermissions.file.default.recursivedeleteFolder = 1\n[end]")]),
            ]];
            // The first request of all is the login
            yield $name . ', login with conditions' => [$login($name), [$name => "[backend.user.isLoggedIn && foo()]\noracle.a = 1\n[end]\n[backend.user.isAdmin]\nsetup.default.titleLen = 33\n[else]\nsetup.default.titleLen = 44\n[end]"]];
        }
        yield 'login with a condition that throws' => [$login('editor'), ['editor' => "[page.uid == 1]\noracle.a = 1\n[end]"]];
        yield 'zone of the instance' => [[
            ...$login('editor'),
            $show([$user(2, $wrapped('date("d.m.Y H:i") == "05.12.2024 13:34"'))], '', ['at' => 1733402096]),
            $show([$user(2, $wrapped('date("e") == "Europe/Berlin"'))], '', ['at' => 1733402096]),
        ], [], ['SYS' => ['phpTimeZone' => 'Europe/Berlin']]];
    }
}
