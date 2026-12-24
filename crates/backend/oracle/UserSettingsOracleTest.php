<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Localization\DateFormatter;
use TYPO3\CMS\Core\Localization\Locales;
use TYPO3\CMS\Core\Resource\StorageRepository;
use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/BackendModulesOracleTest.php';
require_once __DIR__ . '/SudoModeRecording.php';

/**
 * Records the user settings (`user_setup`): the form with its fields, access by user TSconfig,
 * saving, language, avatar, password with the policy and the sessions it ends, email with step-up
 * authentication, reset to the defaults, and submissions for other users and fields.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/UserSettingsOracleTest.php
 */
final class UserSettingsOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'user-settings.json';

    private const IMAGES = 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/';

    /**
     * Content or `@<path below the repository>`; files of `fileadmin/` in the order of their uid.
     */
    private const FILES = [
        'fileadmin/user_upload/face.jpg' => '@' . self::IMAGES . 'file.jpg',
        'fileadmin/user_upload/other.png' => '@' . self::IMAGES . 'file.png',
        'fileadmin/user_upload/notes.txt' => "Not an image\n",
        'fileadmin/private/secret.jpg' => '@' . self::IMAGES . 'file.gif',
        'typo3conf/l10n/de/backend/Resources/Private/Language/de.user_profile.xlf' => '@crates/backend/oracle/UserSettingsFixtures/de.user_profile.xlf',
    ];

    private const MTIME = 1767225600;

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['sitename' => 'Rust Modules', 'systemMaintainers' => [1]],
    ];

    protected function setUp(): void
    {
        parent::setUp();
        self::switchCli(false);
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_filemounts');
        GeneralUtility::rmdir($this->instancePath . '/fileadmin', true);
        foreach (self::FILES as $file => $content) {
            GeneralUtility::mkdir_deep(dirname($this->instancePath . '/' . $file));
            $content = str_starts_with($content, '@') ? file_get_contents(rtrim(ORIGINAL_ROOT, '/') . '/' . substr($content, 1)) : $content;
            file_put_contents($this->instancePath . '/' . $file, $content);
            touch($this->instancePath . '/' . $file, self::MTIME);
        }
        $storage = $this->get(StorageRepository::class)->findByUid(1);
        foreach (array_keys(self::FILES) as $file) {
            if (str_starts_with($file, 'fileadmin/')) {
                $storage->getFile(substr($file, strlen('fileadmin')));
            }
        }
        $connection->insert('sys_filemounts', ['uid' => 1, 'title' => 'Uploads', 'identifier' => '1:/user_upload/']);
        $connection->update('be_groups', ['groupMods' => 'web_layout,records,user_setup', 'file_mountpoints' => '1', 'file_permissions' => 'readFolder,readFile'], ['uid' => 1]);
        $connection->insert('be_users', ['uid' => 3, 'pid' => 0, 'username' => 'second', 'admin' => 1, 'realName' => 'Second & "last"', 'email' => 'second@example.com', 'lang' => 'default']);
    }

    protected function tearDown(): void
    {
        self::switchCli(true);
        parent::tearDown();
    }

    /**
     * Update signals are only stored for web requests.
     */
    private static function switchCli(bool $cli): void
    {
        Environment::initialize(
            Environment::getContext(),
            $cli,
            Environment::isComposerMode(),
            Environment::getProjectPath(),
            Environment::getPublicPath(),
            Environment::getVarPath(),
            Environment::getConfigPath(),
            Environment::getCurrentScript(),
            Environment::isWindows() ? 'WINDOWS' : 'UNIX',
        );
    }

    /**
     * The weekdays of the setting "first day of the week" in the languages of the backend.
     */
    #[Test]
    public function weekdayNames(): void
    {
        $formatter = new DateFormatter();
        $lines = '';
        foreach (array_keys($this->get(Locales::class)->getLanguages()) as $language) {
            $locale = (string)$this->get(Locales::class)->createLocale($language);
            $names = array_map(static fn(int $day): string => $formatter->strftime('%A', new \DateTime('Sunday +' . $day . ' days'), $locale), range(0, 6));
            $lines .= $locale . "\t" . implode("\t", $names) . "\n";
        }
        file_put_contents(__DIR__ . '/../src/weekday_names.tsv', $lines);
        self::assertStringContainsString("de\tSonntag\tMontag", $lines);
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['cli'] = false;
        $environment['files'] = self::FILES;
        $environment['mtime'] = self::MTIME;
        return $environment;
    }

    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = SudoModeRecording::sessions(parent::observedTables());
        foreach ([
            'be_users' => 'uid, username, password, email, realName, lang, admin, usergroup, avatar, tstamp, lastlogin, uc, user_settings',
            'sys_file_reference' => '*',
            'sys_history' => '*',
            'sys_refindex' => 'tablename, recuid, field, ref_table, ref_uid',
        ] as $table => $columns) {
            $tables[$table] = $connection->executeQuery('SELECT ' . $columns . ' FROM ' . $table . ' ORDER BY ' . ($table === 'sys_refindex' ? '1, 2, 3' : 'uid'))->fetchAllAssociative();
        }
        return $tables;
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $with = static fn(array $step, array $options): array => [$step[0], $step[1], $options + ($step[2] ?? [])];
        $in = static fn(string $session, array $steps): array => array_map(static fn(array $step): array => $with($step, ['session' => $session]), $steps);
        $login = static fn(string $username, string $password = self::PASSWORD): array => [
            ['GET', $https . '/typo3/login', ['compare' => false]],
            ['POST', $https . '/typo3/login?loginProvider=1433416747', ['compare' => false, 'body' => [
                'login_status' => 'login',
                'username' => $username,
                'p_field' => '',
                'userident' => $password,
                'loginRefresh' => '',
                '__RequestToken' => '{requestToken}',
                'commandLI' => '',
            ]]],
            ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login'], 'compare' => false]],
        ];
        $path = '/typo3/module/user/setup';
        $headers = ['headers' => ['Referer' => $https . '/typo3/main']];
        $open = ['GET', $https . $path . '?token={token:' . $path . '}', $headers];
        // What the browser sends for the form of a user, with changes
        $form = static fn(int $uid, array $changes, array $more = []): array => [
            'data' => $more + [
                'be_users_settings' => [$uid => array_filter($changes + [
                    'be_users__realName' => $uid === 2 ? 'Editor' : 'Admin',
                    'be_users__email' => $uid === 2 ? 'editor@example.com' : 'admin@example.com',
                    'user_settings__emailMeAtLogin' => '0',
                    'be_users__avatar' => '0',
                    'be_users__lang' => 'en',
                    'user_settings__colorScheme' => 'auto',
                    'user_settings__theme' => 'modern',
                    'user_settings__startModule' => '',
                    'user_settings__backendTitleFormat' => 'titleFirst',
                    'user_settings__dateTimeFirstDayOfWeek' => '',
                    'user_settings__titleLen' => '50',
                    'user_settings__edit_docModuleUpload' => '1',
                    'user_settings__contextualRecordEdit' => '1',
                    'user_settings__showHiddenFilesAndFolders' => '0',
                    'user_settings__displayRecentlyUsed' => '1',
                    'user_settings__copyLevels' => '0',
                ], static fn(mixed $value): bool => $value !== null)],
                'save' => '1',
                'setValuesToDefault' => '0',
            ],
        ];
        $send = static fn(array $body, string $token = '{field:formToken}'): array => [
            'POST',
            $https . $path . '?token={token:' . $path . '}',
            $headers + ['body' => $body + ['formToken' => $token]],
        ];
        $admin = static fn(array $changes, array $more = []): array => $send($form(1, $changes, $more));
        $editor = static fn(array $changes, array $more = []): array => $send($form(2, $changes, $more));
        $follow = static fn(string $path): array => ['GET', $https . '{url:' . $path . '}', $headers];
        $verify = static fn(string $password): array => ['POST', $https . '{url:/typo3/ajax/sudo-mode/verify}', $headers + ['body' => ['password' => $password]]];
        $confirm = [$follow('/typo3/sudo-mode/module'), $verify(self::PASSWORD), $follow('/typo3/sudo-mode/apply')];
        $topbar = ['GET', $https . '/typo3/ajax/topbar?token={token:/typo3/ajax/topbar}'];
        $password = static fn(string $new, ?string $again = null): array => ['be_users__password' => $new, 'user_settings__password2' => $again ?? $new];
        $everything = [
            'user_settings__emailMeAtLogin' => '1',
            'user_settings__colorScheme' => 'dark',
            'user_settings__theme' => 'classic',
            'user_settings__startModule' => 'records',
            'user_settings__backendTitleFormat' => 'sitenameFirst',
            'user_settings__dateTimeFirstDayOfWeek' => '2',
            'user_settings__titleLen' => '30',
            'user_settings__edit_docModuleUpload' => '0',
            'user_settings__contextualRecordEdit' => '0',
            'user_settings__showHiddenFilesAndFolders' => '1',
            'user_settings__displayRecentlyUsed' => '0',
            'user_settings__copyLevels' => '<b>3</b>',
        ];

        foreach (['admin' => 1, 'editor' => 2] as $user => $uid) {
            $save = static fn(array $changes, array $more = []): array => $send($form($uid, $changes, $more));
            yield $user => [[
                ...$login($user),
                $open,
                $save([]),
                $save($everything),
                $open,
                // only what differs is a change
                $save($everything),
                $save(['be_users__realName' => 'New "name" & <b>more</b>'] + $everything),
                $save(['be_users__realName' => str_repeat('0123456789', 9)] + $everything),
                $topbar,
            ]];
            yield $user . ' reset' => [[
                ...$login($user),
                $open,
                $save(['be_users__realName' => 'Changed'] + $everything),
                $save(['be_users__realName' => 'Not saved', 'be_users__lang' => 'de', 'user_settings__theme' => 'fresh'], ['setValuesToDefault' => '1']),
                $open,
            ]];
            yield $user . ' form protection' => [[
                ...$login($user),
                $open,
                $send($form($uid, $everything), 'wrong'),
                $open,
                $send($form($uid, $everything), ''),
                $with($send($form($uid, $everything)), ['body' => $form($uid, $everything)]),
                ['GET', $https . $path . '?token={token:' . $path . '}&' . http_build_query($form($uid, $everything)) . '&formToken={field:formToken}', $headers],
                ['POST', $https . $path . '?token=wrong', $headers + ['body' => $form($uid, $everything) + ['formToken' => '{field:formToken}']]],
                $send($form($uid, array_filter($everything, static fn(string $name): bool => str_starts_with($name, 'user_settings'), ARRAY_FILTER_USE_KEY) + array_fill_keys(['be_users__realName', 'be_users__email', 'be_users__avatar', 'be_users__lang'], null))),
                // neither "save" nor "setValuesToDefault"
                $save($everything, ['save' => '0']),
                // the token of another form
                $send($form($uid, $everything), '{token:/typo3/main}'),
            ]];
            yield $user . ' other fields and users' => [[
                ...$login($user),
                $open,
                $save([
                    'be_users__admin' => '1',
                    'be_users__usergroup' => '',
                    'be_users__username' => 'renamed',
                    'be_users__disable' => '1',
                    'be_users__TSconfig' => 'options.clearCache.all = 1',
                    'be_users__password2' => 'x',
                    'user_settings__admin' => '1',
                    'user_settings__email' => 'user-settings@example.com',
                    'user_settings__realName' => 'User settings',
                    'user_settings__password' => 'Password.2',
                    'user_settings__avatar' => '2',
                    'user_settings__mfaProviders' => '{"totp":[]}',
                    'user_settings__moduleData' => 'x',
                    'user_settings__recentIds' => 'x',
                    'user_settings__unknown' => 'x',
                    'unknown' => 'x',
                    'be_users__' => 'x',
                ]),
                $save($everything, ['be_users' => [2 => ['admin' => '1'], 1 => ['admin' => '0']], 'be_groups' => [1 => ['title' => 'x']]]),
                // the settings of somebody else
                $send($form(3 - $uid, ['be_users__realName' => 'Somebody else'] + $everything)),
                $send($form(3, ['be_users__realName' => 'Somebody else'] + $everything)),
            ]];
            yield $user . ' language' => [[
                ...$login($user),
                $open,
                $save(['be_users__lang' => 'de']),
                $open,
                $save(['be_users__lang' => 'de', 'user_settings__titleLen' => '60']),
                $save(['be_users__lang' => 'xx']),
                $save(['be_users__lang' => 'en']),
                $save(['be_users__lang' => null]),
            ]];
            yield $user . ' email' => [[
                ...$login($user),
                $open,
                $save(['be_users__email' => 'new@example.com', 'be_users__realName' => 'New name'] + $everything),
                ...$confirm,
                $save(['be_users__email' => 'again@example.com', 'be_users__realName' => 'New name'] + $everything),
                $save(['be_users__email' => 'no email', 'be_users__realName' => 'New name'] + $everything),
            ]];
            yield $user . ' avatar' => [[
                ...$login($user),
                $open,
                $save(['be_users__avatar' => '1']),
                $open,
                $topbar,
                $save(['be_users__avatar' => '1']),
                $save(['be_users__avatar' => '2']),
                $save(['be_users__avatar' => '']),
                // a text file, a file outside of the mounts and a missing file remove the image
                $save(['be_users__avatar' => '3']),
                $topbar,
                $save(['be_users__avatar' => '4']),
                $save(['be_users__avatar' => '99']),
                $save(['be_users__avatar' => '2']),
                $save(['be_users__avatar' => 'delete']),
                $open,
            ]];
        }
        yield 'password' => [[
            ...$login('editor'),
            ...$in('editor elsewhere', $login('editor')),
            ...$in('admin', $login('admin')),
            $open,
            $editor($password('Password.2', 'Password.3')),
            $editor($password('short')),
            $editor($password('password.without.digits')),
            $editor($password('', 'Password.2')),
            $editor(['be_users__password' => 'Password.2']),
            // nothing has changed so far
            ...$in('editor elsewhere', [$topbar]),
            $editor(['be_users__realName' => 'With password'] + $password('Password.2')),
            $confirm[0],
            $verify('wrong'),
            $confirm[1],
            $confirm[2],
            ...$in('editor elsewhere', [$topbar]),
            ...$in('admin', [$topbar]),
            $topbar,
            // the current password again, and a grant for one change only
            $editor($password('Password.2')),
            $editor($password('Password.4')),
            ...$in('later', $login('editor')),
            ...$in('later with the new password', $login('editor', 'Password.4')),
        ]];
        yield 'password of the current hash' => [[
            ...$login('admin'),
            $with($open, ['sql' => ["UPDATE be_users SET password = '\$2y\$10\$BxIQdM4p/I/psJaqBmrz1OCQ/KCmVeYHvxplkSYU4MOGlpcg1/J0e' WHERE uid = 1"]]),
            $admin($password('installer')),
            $admin($password('Password.1')),
        ]];
        $switched = "UPDATE be_sessions SET ses_data = replace(ses_data, 'a:1:{', 'a:2:{s:10:\"backuserid\";i:%d;')";
        yield 'switched to a maintainer' => [[
            ...$login('admin'),
            $with($open, ['sql' => [sprintf($switched, 3)]]),
            $admin($password('Password.1')),
            $admin(['user_settings__theme' => 'fresh']),
        ]];
        yield 'names of columns in the settings' => [[
            ...$login('editor'),
            ['POST', $https . '/typo3/ajax/usersettings/process?token={token:/typo3/ajax/usersettings/process}', ['compare' => false, 'body' => ['action' => 'set', 'key' => 'realName', 'value' => 'Old setting']]],
            $open,
            $editor(['user_settings__theme' => 'fresh']),
        ]];
        yield 'switched to an editor' => [[
            ...$login('editor'),
            // the password in use is allowed again for a user somebody switched to
            $with($open, ['sql' => [
                sprintf($switched, 1),
                "UPDATE be_users SET password = '" . crypt(base64_encode(hash('sha384', 'Password.1', true)), '$2y$10$abcdefghijklmnopqrstuu') . "' WHERE uid = 2",
            ]]),
            $editor($password('Password.1')),
        ]];
        yield 'disabled fields' => [[
            ...$login('editor'),
            $open,
            $editor($everything + ['be_users__realName' => 'Not shown', 'be_users__avatar' => '1'] + $password('Password.2')),
            $editor($everything + ['be_users__lang' => 'de']),
        ], ['editor' => implode("\n", array_map(
            static fn(string $field): string => 'setup.fields.' . $field . '.disabled = 1',
            ['password', 'realName', 'avatar', 'lang', 'theme', 'copyLevels', 'mfaProviders', 'unknown']
        ))]];
        yield 'overridden values' => [[
            ...$login('editor'),
            $open,
            $editor(['be_users__lang' => 'de'] + $everything),
            $editor($everything, ['setValuesToDefault' => '1']),
        ], ['editor' => "setup.override.theme = fresh\nsetup.override.titleLen = 20\nsetup.override.lang = en\nsetup.default.copyLevels = 4\nsetup.default.colorScheme = light"]];
        yield 'without access to the module' => [[
            ...$login('editor'),
            $with($open, ['sql' => ["UPDATE be_groups SET groupMods = 'web_layout'"]]),
            $editor($everything),
        ]];
        yield 'names with markup' => [[
            ...$login('second'),
            $open,
            $topbar,
        ]];
        yield 'multi-factor authentication' => [[
            ...$login('admin'),
            $open,
            $admin(['be_users__email' => 'new@example.com']),
            $follow('/typo3/mfa'),
            ...$confirm,
            $with($follow('/typo3/mfa'), ['ported' => false]),
        ]];
        yield 'invalid values' => [[
            ...$login('admin'),
            $open,
            $admin(['user_settings__theme' => ['array']]),
            $admin(['be_users__avatar' => ['1']]),
            $admin(['user_settings__titleLen' => '-5', 'user_settings__copyLevels' => 'text', 'user_settings__colorScheme' => 'unknown', 'user_settings__startModule' => 'unknown']),
            $open,
            ['PUT', $https . $path . '?token={token:' . $path . '}', $headers],
        ]];
    }
}
