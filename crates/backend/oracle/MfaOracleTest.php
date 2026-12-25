<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Backend\CodeEditor\CodeEditor;
use TYPO3\CMS\Core\Authentication\Mfa\Provider\Totp;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Crypto\PasswordHashing\PasswordHashFactory;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/BackendModulesOracleTest.php';
require_once __DIR__ . '/Clock.php';
require_once __DIR__ . '/SudoModeRecording.php';

/**
 * Records multi-factor authentication of backend users: the second step of the login with its
 * attempts and lock, the module to set providers up, the setup a login may require, the mails about
 * failures, and administrators who deactivate providers of others.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/MfaOracleTest.php
 */
final class MfaOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'mfa.json';

    private const HTTPS = 'https://localhost';
    private const SECRET = 'KRMVATZTJFZUC53FONXW2ZJBKRMVATZT';
    private const OTHER_SECRET = 'JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP';
    private const CODES = ['11111111', '22222222'];

    protected function setUp(): void
    {
        $this->configurationToUseInTestInstance['SYS']['systemMaintainers'] = [1];
        $this->configurationToUseInTestInstance['MAIL'] = [
            'transport' => 'mbox',
            'transport_mbox_file' => static::getInstancePath() . '/typo3temp/var/log/mails.mbox',
            'defaultMailFromAddress' => 'typo3@example.com',
            'defaultMailFromName' => 'TYPO3 Oracle',
        ];
        parent::setUp();
        $hash = GeneralUtility::makeInstance(PasswordHashFactory::class)->getDefaultHashInstance('BE');
        $codes = array_map($hash->getHashedPassword(...), self::CODES);
        $totp = ['secret' => self::SECRET, 'active' => true, 'created' => 1700000000, 'updated' => 1700000000];
        $recovery = ['codes' => $codes, 'active' => true, 'created' => 1700000000, 'updated' => 1700000000];
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('be_users');
        $user = ['pid' => 0, 'admin' => 0, 'usergroup' => 1, 'lang' => 'default', 'options' => 3];
        foreach ([
            3 => ['username' => 'totp', 'email' => 'totp@example.com', 'realName' => 'Täter "T" Otp', 'mfa' => ['totp' => $totp]],
            4 => ['username' => 'both', 'email' => 'both@example.com', 'mfa' => ['totp' => $totp + ['name' => 'My <b>phone</b>', 'lastUsed' => 1700000100], 'recovery-codes' => $recovery]],
            // only works together with another one
            5 => ['username' => 'codes', 'mfa' => ['recovery-codes' => $recovery]],
            6 => ['username' => 'locked', 'email' => 'locked@example.com', 'mfa' => ['totp' => ['attempts' => 3] + $totp, 'recovery-codes' => ['codes' => []] + $recovery]],
            7 => ['username' => 'inactive', 'mfa' => ['totp' => ['active' => false] + $totp, 'unknown' => ['active' => true]]],
            8 => ['username' => 'german', 'lang' => 'de', 'email' => 'invalid', 'mfa' => ['totp' => $totp]],
            9 => ['username' => 'second', 'admin' => 1, 'mfa' => ['totp' => $totp]],
            10 => ['username' => 'maintained', 'admin' => 1],
            11 => ['username' => 'gone', 'deleted' => 1, 'mfa' => ['totp' => $totp]],
            12 => ['username' => 'hidden', 'disable' => 1, 'mfa' => ['totp' => $totp, 'recovery-codes' => $recovery]],
        ] as $uid => $row) {
            if (isset($row['mfa'])) {
                $row['mfa'] = json_encode($row['mfa']);
            }
            $connection->insert('be_users', ['uid' => $uid] + $row + $user);
        }
        // A provider that is not allowed cannot be used
        $connection->executeStatement("UPDATE be_groups SET mfa_providers = 'totp,recovery-codes', groupMods = 'web_layout,records,user_setup'");
        // Only those on the root page are found
        foreach ([1 => 6, 2 => 0] as $uid => $pid) {
            $connection->insert('fe_users', ['uid' => $uid, 'pid' => $pid, 'username' => 'member' . $uid, 'password' => 'x', 'mfa' => json_encode(['totp' => $totp])]);
        }
    }

    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = SudoModeRecording::sessions(parent::observedTables());
        $tables['be_users'] = $connection->executeQuery('SELECT uid, username, mfa, password_reset_token, lastlogin, uc FROM be_users ORDER BY uid')->fetchAllAssociative();
        $tables['fe_users'] = $connection->executeQuery('SELECT uid, mfa FROM fe_users ORDER BY uid')->fetchAllAssociative();
        return $tables;
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['confVars']['MAIL'] = $GLOBALS['TYPO3_CONF_VARS']['MAIL'];
        $codeEditor = GeneralUtility::makeInstance(CodeEditor::class);
        return $environment + [
            'uniqueIds' => true,
            'maxUploadFileSize' => GeneralUtility::getMaxUploadFileSize(),
            'codeEditor' => json_decode(json_encode((new \ReflectionMethod($codeEditor, 'buildConfiguration'))->invoke($codeEditor)), true),
        ];
    }

    /**
     * `{totp:<secret>:<periods>}` is the code of the time of the request or of periods before or after
     * it, with the secret of the latest form for "form"; `{recoveryCode:<number>}` one of the latest
     * codes shown, `{recoveryCodes}` all of them as the form has them.
     */
    protected function resolvePlaceholders(mixed $value, array $bodies): mixed
    {
        if (is_array($value)) {
            return array_map(fn(mixed $item): mixed => $this->resolvePlaceholders($item, $bodies), $value);
        }
        if (is_string($value)) {
            $value = preg_replace_callback('/\\{totp:([^:}]+):(-?\\d+)\\}/', function (array $found) use ($bodies): string {
                $secret = $found[1] === 'form' ? $this->resolvePlaceholders('{field:secret}', $bodies) : $found[1];
                return (new Totp($secret))->generateTotp(intdiv($this->requestTime, 30) + (int)$found[2]);
            }, $value);
            $value = preg_replace_callback('/\\{recoveryCode(?:s|:(\\d+))\\}/', static function (array $found) use ($bodies): string {
                foreach (array_reverse($bodies) as $body) {
                    if (preg_match('/\\d{8}(?:\\s\\d{8}){7}/', $body, $codes)) {
                        $codes = preg_split('/\\s/', $codes[0]);
                        return isset($found[1]) ? $codes[(int)$found[1]] : implode("\n", $codes);
                    }
                }
                return '';
            }, $value);
        }
        return parent::resolvePlaceholders($value, $bodies);
    }

    public static function scenarios(): \Generator
    {
        $https = self::HTTPS;
        $forbid = "UPDATE be_groups SET mfa_providers = ''";
        $in = static fn(string $session, array $steps): array => array_map(static fn(array $step): array => [$step[0], $step[1], ['session' => $session] + ($step[2] ?? [])], $steps);
        $at = static fn(int $time, array $steps): array => array_map(static fn(array $step): array => [$step[0], $step[1], ['time' => $time] + ($step[2] ?? [])], $steps);
        $sql = static fn(array $step, string ...$statements): array => [$step[0], $step[1], ['sql' => $statements] + ($step[2] ?? [])];
        $referer = ['headers' => ['Referer' => $https . '/typo3/main']];
        $loginPage = ['GET', $https . '/typo3/login', ['compare' => false]];
        $login = static fn(string $username, string $query = ''): array => ['POST', $https . '/typo3/login?loginProvider=1433416747' . $query, ['body' => [
            'login_status' => 'login', 'username' => $username, 'p_field' => '', 'userident' => self::PASSWORD, 'loginRefresh' => '', '__RequestToken' => '{requestToken}', 'commandLI' => '',
        ]]];
        $main = ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login'], 'compare' => false]];
        // Until the second step
        $start = static fn(string $username, string $query = ''): array => [$loginPage, $login($username, $query), ['GET', $https . '{url:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login']]]];
        $auth = ['GET', $https . '{url:/typo3/auth/mfa}', $referer];
        $page = static fn(string $path, string $query = '', array $body = []): array => [
            $body === [] ? 'GET' : 'POST',
            $https . $path . '?token={token:' . $path . '}' . ($query !== '' ? '&' . $query : ''),
            $referer + ($body !== [] ? ['body' => $body] : []),
        ];
        $verify = static fn(array $body, string $query = ''): array => $page('/typo3/auth/mfa', 'action=verify' . $query, ['identifier' => 'totp'] + $body);
        $totp = static fn(int $offset = 0, string $secret = self::SECRET): array => ['totp' => '{totp:' . $secret . ':' . $offset . '}'];
        $afterLogin = ['GET', $https . '/typo3/login'];
        $signedIn = static fn(string $username, array $body = []): array => [...$start($username), $auth, $verify($body ?: $totp()), $afterLogin, $main];
        $follow = static fn(string $path): array => ['GET', $https . '{url:' . $path . '}', $referer];
        $confirm = [
            $follow('/typo3/sudo-mode/module'),
            ['POST', $https . '{url:/typo3/ajax/sudo-mode/verify}', $referer + ['body' => ['password' => self::PASSWORD]]],
            $follow('/typo3/sudo-mode/apply'),
        ];

        yield 'code' => [[...$start('totp'), $auth, $verify($totp()), $afterLogin, $main, $page('/typo3/module/content/records', 'id=1')]];
        yield 'code with blanks' => [[...$start('totp'), $auth, $verify(['totp' => ' {totp:' . self::SECRET . ':0} '])]];
        yield 'code in the URL' => [[...$start('totp'), $auth, ['POST', $https . '/typo3/auth/mfa?{query:token:/typo3/auth/mfa}&action=verify&identifier=totp&totp={totp:' . self::SECRET . ':0}', $referer]]];
        yield 'verification with GET' => [[...$start('totp'), $auth, ['GET', $https . '/typo3/auth/mfa?{query:token:/typo3/auth/mfa}&action=verify&identifier=totp&totp={totp:' . self::SECRET . ':0}', $referer]]];
        foreach ([-2, -1, 1, 2] as $offset) {
            yield 'code of period ' . $offset => [[...$start('totp'), $auth, $verify($totp($offset))]];
        }
        // Upstream accepts a code more than once
        yield 'code twice' => [[
            ...$at(0, [...$start('totp'), $auth, $verify($totp())]),
            ...$in('other', $at(1, [...$start('totp'), $auth, $verify($totp())])),
        ]];
        yield 'lock' => [[
            ...$start('totp'),
            $auth,
            $verify($totp(5)),
            $auth,
            $verify(['totp' => '000000']),
            $verify($totp(0, self::OTHER_SECRET)),
            $auth,
            // too late
            $verify($totp()),
            ...$in('again', [...$start('totp'), $auth, $verify($totp())]),
        ]];
        yield 'attempts start again after a success' => [[
            ...$start('totp'), $auth, $verify($totp(5)), $verify($totp(5)), $verify($totp()),
            ...$in('again', [...$start('totp'), $auth, $verify($totp(5)), $verify($totp(5)), $verify($totp())]),
        ]];
        yield 'nothing entered' => [[...$start('totp'), $auth, $verify(['totp' => '']), $afterLogin]];
        yield 'code as array' => [[...$start('totp'), $auth, $verify(['totp' => ['a']])]];
        yield 'strange codes' => [[...$start('both'), $auth, $verify(['totp' => '1']), $verify(['totp' => "\u{ff11}\u{ff12}3456"])]];
        yield 'cancel' => [[...$start('totp'), $auth, ['GET', $https . '{url:/typo3/auth/mfa}', $referer], $page('/typo3/auth/mfa', 'action=cancel'), $afterLogin]];
        yield 'actions' => [[...$start('totp'), $auth, $page('/typo3/auth/mfa', 'action=other'), $page('/typo3/auth/mfa', 'action=verify'), $page('/typo3/auth/mfa', 'action=auth')]];
        yield 'providers' => [[
            ...$start('both'),
            $auth,
            $page('/typo3/auth/mfa', 'identifier=recovery-codes'),
            $page('/typo3/auth/mfa', 'identifier=unknown'),
            $page('/typo3/auth/mfa'),
            $page('/typo3/auth/mfa', 'action=verify&identifier=recovery-codes', ['rc' => '12345678']),
            $page('/typo3/auth/mfa', 'identifier=recovery-codes&failure=1'),
            $page('/typo3/auth/mfa', 'action=verify&identifier=recovery-codes', ['rc' => ' 11111111 ']),
        ]];
        yield 'recovery codes' => [[
            ...$start('both'), $auth, $page('/typo3/auth/mfa', 'action=verify&identifier=recovery-codes', ['rc' => '11111111']), $afterLogin,
            // each once
            ...$in('second', [...$start('both'), $auth, $page('/typo3/auth/mfa', 'action=verify&identifier=recovery-codes', ['rc' => '11111111']), $page('/typo3/auth/mfa', 'action=verify&identifier=recovery-codes', ['rc' => '22222222'])]),
            // none is left
            ...$in('third', [...$start('both'), $auth, $page('/typo3/auth/mfa', 'identifier=recovery-codes'), $page('/typo3/auth/mfa', 'action=verify&identifier=recovery-codes', ['rc' => '22222222'])]),
        ]];
        yield 'preferred provider' => [[
            $sql($loginPage, "UPDATE be_users SET uc = '" . serialize(['mfa' => ['defaultProvider' => 'recovery-codes']]) . "' WHERE uid = 4", "UPDATE be_users SET uc = '" . serialize(['mfa' => ['defaultProvider' => 'recovery-codes']]) . "' WHERE uid = 3"),
            $login('both'),
            $follow('/typo3/main'),
            $auth,
            ...$in('totp', $start('totp')),
        ]];
        yield 'everything locked' => [[...$start('locked'), $auth, $page('/typo3/auth/mfa', 'identifier=recovery-codes'), $page('/typo3/auth/mfa', 'action=verify&identifier=recovery-codes', ['rc' => '11111111'])]];
        foreach (['codes', 'inactive'] as $username) {
            yield 'without active provider: ' . $username => [[...$start($username)]];
        }
        yield 'german' => [[...$start('german'), $auth, $verify($totp(5)), $auth, $verify($totp())]];
        // The first step alone opens nothing
        yield 'other requests before the second step' => [[
            ...$start('totp'),
            $auth,
            ['GET', $https . '/typo3/main'],
            ['GET', $https . '/typo3/module/web/layout?id=1'],
            ['GET', $https . '/typo3/module/web/layout?token={query:token:/typo3/auth/mfa}&id=1', $referer],
            ['GET', $https . '/typo3/ajax/page/tree/fetchData', $referer],
            ['GET', $https . '/typo3/ajax/login/timedout'],
            ['POST', $https . '/typo3/ajax/login/refresh'],
            ['GET', $https . '/typo3/login'],
            ['GET', $https . '/typo3/login?loginRefresh=1', ['compare' => false]],
            ['GET', $https . '/typo3/setup/mfa', $referer],
            ['GET', $https . '/typo3/mfa', $referer],
            ['GET', $https . '/typo3/logout'],
            ['GET', $https . '/typo3/login/password-reset/forget'],
            ['POST', $https . '/typo3/ajax/logout'],
            ['GET', $https . '/typo3/main'],
        ]];
        // Hidden pages are only for those who have finished both steps
        yield 'preview' => [[...$start('totp'), $auth, $sql(['GET', $https . '/two-columns'], 'UPDATE pages SET hidden = 1 WHERE uid = 2'), $verify($totp()), ['GET', $https . '/two-columns']]];
        yield 'ajax login' => [[$loginPage, ['POST', $https . '/typo3/ajax/login', $login('totp')[2]], ['GET', $https . '/typo3/main']]];
        yield 'second step without the first' => [[$loginPage, ['GET', $https . '/typo3/auth/mfa?identifier=totp'], ['POST', $https . '/typo3/auth/mfa?action=verify', ['body' => ['identifier' => 'totp', 'totp' => '1']]], ['GET', $https . '/typo3/setup/mfa']]];
        yield 'second step with an inactive provider' => [[...$start('totp'), $auth, $page('/typo3/auth/mfa', 'identifier=recovery-codes')]];
        yield 'second step after the second step' => [[...$signedIn('totp'), $page('/typo3/auth/mfa', 'identifier=totp'), $verify($totp()), $page('/typo3/setup/mfa')]];
        yield 'redirect' => [[
            ['GET', $https . '/typo3/login?redirect=web_layout&redirectParams=id%3D1'],
            $login('totp', '&redirect=web_layout&redirectParams=id%3D1'),
            ['GET', $https . '{url:/typo3/main}', $referer],
            $auth,
            $verify($totp(5), '&redirect=web_layout&redirectParams=id%3D1'),
            $auth,
            $verify($totp(), '&redirect=web_layout&redirectParams=id%3D1'),
            ['GET', $https . '{url:/typo3/login}'],
        ]];
        yield 'module before the login' => [[$loginPage, ['GET', $https . '/typo3/module/web/layout?id=1'], $login('totp', '&redirect=web_layout&redirectParams=id%3D1'), ['GET', $https . '/typo3/module/web/layout?id=1', $referer], $auth]];
        yield 'styling' => [
            [...$start('both'), $auth],
            [],
            ['EXTENSIONS' => ['backend' => ['loginHighlightColor' => '#abcdef', 'loginBackgroundImage' => 'EXT:backend/Resources/Public/Images/Backend/typo3-topbar@2x.png', 'loginFootnote' => 'Footnote <b>&</b>']]],
        ];
        yield 'login mails' => [
            [...$start('totp'), $auth, $verify($totp(5)), $verify($totp())],
            [],
            ['BE' => ['warning_mode' => 1, 'warning_email_addr' => 'warn@example.com']],
        ];
        yield 'warning about failures' => [
            [...$start('both'), $auth, $verify($totp(5)), $verify($totp(5)), $verify($totp(5)), $page('/typo3/auth/mfa', 'action=verify&identifier=recovery-codes', ['rc' => '12345678'])],
            [],
            ['BE' => ['warning_email_addr' => 'warn@example.com']],
        ];
        yield 'failure without mail server' => [
            [...$start('totp'), $auth, $verify($totp(5)), $auth, $verify($totp())],
            [],
            ['MAIL' => ['transport' => 'smtp', 'transport_smtp_server' => '127.0.0.1:1']],
        ];
        yield 'link to reset the password' => [[$sql($loginPage, "UPDATE be_users SET password_reset_token = 'x' WHERE uid = 3"), $login('totp'), $follow('/typo3/main'), $sql($auth, "UPDATE be_users SET password_reset_token = 'x' WHERE uid = 3"), $verify($totp())]];
        // Nobody gets in with a provider that is not allowed any more
        yield 'provider not allowed' => [[$sql($loginPage, $forbid), $login('totp'), $follow('/typo3/main'), $auth, $verify($totp()), $page('/typo3/auth/mfa', 'action=cancel')]];
        yield 'provider switched off' => [
            [...$start('both'), $auth, $page('/typo3/auth/mfa', 'identifier=recovery-codes')],
            ['both' => 'auth.mfa.disableProviders = totp'],
        ];

        $module = $page('/typo3/module/user/setup');
        $mfa = static fn(string $query = '', array $body = []): array => $page('/typo3/mfa', $query, $body);
        $activate = static fn(array $body, string $identifier = 'totp'): array => $mfa('action=activate', $body + ['identifier' => $identifier, 'secret' => '{field:secret}', 'checksum' => '{field:checksum}', 'name' => '']);
        $enter = static fn(string $username): array => [
            $loginPage,
            $login($username),
            $main,
            $module,
            $mfa(),
            ...$confirm,
        ];
        yield 'module' => [[
            ...$enter('editor'),
            $mfa('action=setup&identifier=totp'),
            $activate(['totp' => '{totp:form:3}']),
            $mfa('action=setup&identifier=totp'),
            $activate(['totp' => '{totp:form:0}', 'name' => 'Phone <i>1</i>']),
            $mfa('action=overview'),
            // no second step in this session
            $page('/typo3/module/content/records', 'id=1'),
            $mfa('action=setup&identifier=totp'),
            $mfa('action=edit&identifier=totp'),
            $mfa('action=save', ['identifier' => 'totp', 'name' => 'Other']),
            $mfa('action=edit&identifier=totp'),
            $mfa('action=save', ['identifier' => 'totp', 'name' => '', 'defaultProvider' => '1']),
            $mfa('action=setup&identifier=recovery-codes'),
            $mfa('action=activate', ['identifier' => 'recovery-codes', 'recoveryCodes' => '{recoveryCodes}', 'checksum' => '{field:checksum}', 'name' => 'Paper']),
            $mfa('action=overview'),
            $mfa('action=edit&identifier=recovery-codes'),
            $module,
            ...$in('other', [...$start('editor'), $auth]),
            ['POST', $https . '/typo3/auth/mfa?{query:token:/typo3/auth/mfa}&action=verify', ['session' => 'other', 'body' => ['identifier' => 'recovery-codes', 'rc' => '{recoveryCode:0}'], 'links' => '']],
            $mfa('action=save', ['identifier' => 'recovery-codes', 'regenerateCodes' => '1']),
            $mfa('action=edit&identifier=recovery-codes'),
            $mfa('action=deactivate&identifier=totp'),
            $mfa('action=overview'),
            $mfa('action=deactivate&identifier=recovery-codes'),
            $mfa('action=overview'),
        ]];
        yield 'recovery codes alone' => [[
            ...$enter('editor'),
            $mfa('action=setup&identifier=recovery-codes'),
            $mfa('action=overview'),
            $mfa('action=activate', ['identifier' => 'recovery-codes', 'recoveryCodes' => '1', 'checksum' => 'x']),
            $mfa('action=overview'),
        ]];
        yield 'forged setup' => [[
            ...$enter('editor'),
            $mfa('action=setup&identifier=totp'),
            // another secret, another checksum, none
            $activate(['secret' => self::SECRET, 'totp' => '{totp:' . self::SECRET . ':0}']),
            $activate(['checksum' => str_repeat('0', 64), 'totp' => '{totp:form:0}']),
            $activate(['secret' => '', 'checksum' => '', 'totp' => '{totp:form:0}']),
            $activate(['totp' => '']),
            $activate(['identifier' => 'unknown', 'totp' => '{totp:form:0}']),
            $mfa('action=overview'),
        ]];
        yield 'forged recovery codes' => [[
            ...$signedIn('totp'),
            $module,
            $mfa(),
            ...$confirm,
            $mfa('action=setup&identifier=recovery-codes'),
            $mfa('action=activate', ['identifier' => 'recovery-codes', 'recoveryCodes' => "1\n2", 'checksum' => '{field:checksum}']),
            $mfa('action=activate', ['identifier' => 'recovery-codes', 'recoveryCodes' => '{recoveryCodes}', 'checksum' => '']),
            $mfa('action=activate', ['identifier' => 'recovery-codes', 'recoveryCodes' => '', 'checksum' => '']),
            $mfa('action=overview'),
        ]];
        yield 'module of a user with providers' => [[
            ...$signedIn('both'),
            $module,
            $mfa(),
            ...$confirm,
            $mfa('action=edit&identifier=totp'),
            $mfa('action=edit&identifier=recovery-codes'),
            $mfa('action=unlock&identifier=totp'),
            // locked in the meantime
            $sql($mfa('action=overview'), 'UPDATE be_users SET mfa = json_set(mfa, \'$.totp.attempts\', 3) WHERE uid = 4'),
            $mfa('action=edit&identifier=totp'),
            $mfa('action=save', ['identifier' => 'totp', 'name' => 'Not now']),
            $mfa('action=unlock&identifier=totp'),
            $mfa('action=overview'),
            $sql($mfa('action=overview'), 'UPDATE be_users SET mfa = json_set(mfa, \'$."recovery-codes".attempts\', 4) WHERE uid = 4'),
            $mfa('action=unlock&identifier=recovery-codes'),
            $mfa('action=overview'),
            $mfa('action=other'),
            $mfa('action=edit&identifier=unknown'),
            $mfa('action=overview&returnUrl=' . rawurlencode('/typo3/module/web/layout?id=1')),
            $mfa('action=overview&returnUrl=' . rawurlencode('https://example.com/')),
        ]];
        yield 'module with nothing allowed' => [[
            ...$signedIn('totp'), $sql($module, $forbid), $mfa(), ...$confirm, $mfa('action=edit&identifier=totp'), $mfa('action=deactivate&identifier=totp'),
        ]];
        yield 'module of an administrator' => [[$loginPage, $login('admin'), $main, $module, $mfa(), ...$confirm, $mfa('action=setup&identifier=totp'), $activate(['totp' => '{totp:form:-1}']), $mfa()]];
        yield 'module in german' => [[...$signedIn('german'), $module, $mfa(), ...$confirm, $mfa('action=edit&identifier=totp'), $mfa('action=setup&identifier=recovery-codes')]];
        yield 'recommended providers' => [
            [...$enter('editor'), $mfa('action=setup&identifier=totp'), $activate(['totp' => '{totp:form:0}']), $mfa()],
            ['editor' => "auth.mfa.recommendedProvider = recovery-codes"],
            ['BE' => ['recommendedMfaProvider' => 'totp']],
        ];

        $setup = $follow('/typo3/setup/mfa');
        $required = static fn(string $username, string $query = ''): array => [$loginPage, $login($username, $query), $setup];
        yield 'required setup' => [[
            ...$required('editor', '&redirect=web_layout&redirectParams=id%3D1'),
            // nothing else is open
            ['GET', $https . '/typo3/main'],
            ['GET', $https . '/typo3/module/web/layout?id=1', $referer],
            ['GET', $https . '/typo3/ajax/page/tree/fetchData', $referer],
            ['GET', $https . '/typo3/mfa', $referer],
            $page('/typo3/setup/mfa', 'identifier=totp&redirect=web_layout&redirectParams=id%3D1'),
            $page('/typo3/setup/mfa', 'action=activate', ['identifier' => 'totp']),
            $page('/typo3/setup/mfa', 'action=activate&redirect=web_layout&redirectParams=id%3D1', ['identifier' => 'totp', 'secret' => '{field:secret}', 'checksum' => '{field:checksum}', 'totp' => '{totp:form:4}']),
            $setup,
            $page('/typo3/setup/mfa', 'action=activate&redirect=web_layout&redirectParams=id%3D1', ['identifier' => 'totp', 'secret' => '{field:secret}', 'checksum' => '{field:checksum}', 'totp' => '{totp:form:0}', 'name' => 'Required']),
            ['GET', $https . '{url:/typo3/login}'],
            $main,
            $page('/typo3/module/web/layout', 'id=1'),
            $page('/typo3/setup/mfa'),
        ], [], ['BE' => ['requireMfa' => 1]]];
        yield 'actions of the required setup' => [[
            ...$required('editor'),
            $page('/typo3/setup/mfa', 'identifier=recovery-codes'),
            $page('/typo3/setup/mfa', 'identifier=unknown'),
            $page('/typo3/setup/mfa', 'action=activate'),
            $page('/typo3/setup/mfa', 'action=other'),
            $page('/typo3/setup/mfa', 'action=setup', ['identifier' => 'totp']),
            $page('/typo3/setup/mfa', 'action=activate', ['identifier' => 'recovery-codes']),
            $page('/typo3/setup/mfa', 'action=activate', ['identifier' => '']),
            $page('/typo3/setup/mfa', 'action=cancel'),
            $afterLogin,
        ], [], ['BE' => ['requireMfa' => 1]]];
        foreach ([2, 3, 4, 5] as $mode) {
            foreach (['admin', 'maintained', 'editor'] as $username) {
                yield 'required by mode ' . $mode . ' for ' . $username => [[$loginPage, $login($username)], [], ['BE' => ['requireMfa' => $mode]]];
            }
        }
        yield 'required by TSconfig' => [[...$required('editor')], ['editor' => 'auth.mfa.required = 1']];
        yield 'not required by TSconfig' => [[$loginPage, $login('editor')], ['editor' => 'auth.mfa.required = 0'], ['BE' => ['requireMfa' => 1]]];
        yield 'required of a user with a provider' => [[$loginPage, $login('totp'), $setup, $auth, $verify($totp()), $afterLogin, $main], [], ['BE' => ['requireMfa' => 1]]];
        yield 'setup after the second step' => [
            [$loginPage, $login('totp'), $setup, $auth, $verify($totp()), $sql($page('/typo3/setup/mfa'), "UPDATE be_users SET mfa = '' WHERE username = 'totp'")],
            [],
            ['BE' => ['requireMfa' => 1]],
        ];
        yield 'setup not required anymore' => [
            [$loginPage, $login('editor'), $setup, $sql($page('/typo3/setup/mfa'), "UPDATE be_users SET TSconfig = 'auth.mfa.required = 0' WHERE username = 'editor'")],
            [],
            ['BE' => ['requireMfa' => 1]],
        ];
        yield 'required without allowed providers' => [[$sql($loginPage, $forbid), $login('editor'), $setup, $page('/typo3/setup/mfa', 'identifier=totp')], [], ['BE' => ['requireMfa' => 1]]];
        yield 'required with other recommendation' => [[...$required('editor')], ['editor' => 'auth.mfa.recommendedProvider = unknown'], ['BE' => ['requireMfa' => 1, 'recommendedMfaProvider' => '']]];
        yield 'required when switching users' => [[
            $loginPage,
            $login('admin'),
            $main,
            $page('/typo3/module/content/records', 'id=1'),
            $page('/typo3/ajax/switch/user', '', ['targetUser' => '2']),
            ['GET', $https . '/typo3/main'],
            $main,
        ], ['editor' => 'auth.mfa.required = 1']];

        $ajax = static fn(array $body, string $query = 'action=deactivate'): array => $page('/typo3/ajax/mfa', $query, $body);
        $form = static fn(string $table, int $uid): array => $page('/typo3/record/edit', http_build_query(['edit' => [$table => [$uid => 'edit']]]));
        $administrate = [$loginPage, $login('admin'), $main, $page('/typo3/module/content/records', 'id=0')];
        yield 'user form' => [[
            ...$administrate,
            ...array_map(static fn(int $uid): array => $form('be_users', $uid), [3, 4, 5, 6, 7, 9, 2, 1]),
            $form('fe_users', 1),
            $form('fe_users', 2),
        ]];
        yield 'deactivation' => [[
            ...$administrate,
            $ajax(['userId' => '4', 'tableName' => 'be_users', 'provider' => 'recovery-codes']),
            ['POST', $https . '{url:/typo3/ajax/sudo-mode/verify}', $referer + ['body' => ['password' => self::PASSWORD]]],
            $follow('/typo3/sudo-mode/apply'),
            $ajax(['userId' => '4', 'tableName' => 'be_users', 'provider' => 'recovery-codes']),
            $ajax(['userId' => '4', 'tableName' => 'be_users', 'provider' => 'recovery-codes']),
            $ajax(['userId' => '4', 'tableName' => 'be_users', 'provider' => 'unknown']),
            $ajax(['userId' => '5', 'tableName' => 'be_users', 'provider' => 'recovery-codes']),
            $ajax(['userId' => '4', 'tableName' => 'be_users', 'provider' => 'totp']),
            $ajax(['userId' => '4', 'tableName' => 'be_users']),
            $ajax(['userId' => '6', 'tableName' => 'be_users']),
            $ajax(['userId' => '12', 'tableName' => 'be_users']),
            $ajax(['userId' => '11', 'tableName' => 'be_users']),
            $ajax(['userId' => '99', 'tableName' => 'be_users']),
            $ajax(['userId' => '1', 'tableName' => 'fe_users', 'provider' => 'totp']),
            $ajax(['userId' => '2', 'tableName' => 'fe_users', 'provider' => 'totp']),
            $ajax(['userId' => '0', 'tableName' => 'be_users']),
            $ajax(['userId' => '3', 'tableName' => 'pages']),
            $ajax(['userId' => '3', 'tableName' => 'be_users'], 'action=other'),
            $ajax(['userId' => '3', 'tableName' => 'be_users'], 'action='),
            ['GET', $https . '/typo3/ajax/mfa?token={token:/typo3/ajax/mfa}&action=deactivate&userId=3&tableName=be_users', $referer],
        ]];
        yield 'deactivation by others' => [[
            // an administrator who is no maintainer
            $sql($loginPage, "UPDATE be_users SET mfa = (SELECT mfa FROM be_users WHERE uid = 3) WHERE uid = 1"),
            $login('maintained'),
            $main,
            $page('/typo3/module/content/records', 'id=0'),
            $form('be_users', 1),
            $form('be_users', 9),
            $ajax(['userId' => '1', 'tableName' => 'be_users']),
            ['POST', $https . '{url:/typo3/ajax/sudo-mode/verify}', $referer + ['body' => ['password' => self::PASSWORD]]],
            $follow('/typo3/sudo-mode/apply'),
            $ajax(['userId' => '1', 'tableName' => 'be_users']),
            $ajax(['userId' => '9', 'tableName' => 'be_users']),
            ...$in('editor', [
                $loginPage,
                $login('editor'),
                $main,
                $ajax(['userId' => '3', 'tableName' => 'be_users']),
                ['POST', $https . '{url:/typo3/ajax/sudo-mode/verify}', $referer + ['body' => ['password' => self::PASSWORD]]],
                $follow('/typo3/sudo-mode/apply'),
                $ajax(['userId' => '3', 'tableName' => 'be_users']),
            ]),
        ]];
    }

    #[\PHPUnit\Framework\Attributes\DataProvider('scenarios')]
    #[\PHPUnit\Framework\Attributes\Test]
    public function record(array $steps, array $tsConfig = [], array $configuration = []): void
    {
        @mkdir(Environment::getVarPath() . '/log', 0777, true);
        parent::record($steps, $tsConfig, $configuration);
    }
}
