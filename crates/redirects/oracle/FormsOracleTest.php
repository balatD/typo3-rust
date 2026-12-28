<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Redirects;

use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/RedirectsRecording.php';

/**
 * Records the forms of redirects, QR codes and short URLs: the suggested hosts, the fields of each type, who may open
 * them, the buttons in the document header and the list module and the element information of redirects.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/redirects/oracle/FormsOracleTest.php
 */
final class FormsOracleTest extends RedirectsRecording
{
    protected const FIXTURE = '../../../redirects/tests/fixtures/forms.json';

    protected function setUp(): void
    {
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_redirect');
        foreach ([
            ['uid' => 12, 'source_host' => '', 'source_path' => '/no-host', 'redirect_type' => 'qrcode'],
            ['uid' => 13, 'source_host' => 'second.example', 'source_path' => '/<b>"&\'', 'target' => 'javascript:alert(1)', 'redirect_type' => 'short_url', 'description' => '</textarea><script>alert(1)</script>'],
            ['uid' => 14, 'source_host' => 'second.example', 'source_path' => '/no-date', 'createdon' => 0, 'createdby' => 21, 'integrity_status' => 'shadowed'],
            ['uid' => 15, 'source_host' => 'second.example', 'source_path' => '#^/(.*)$#', 'is_regexp' => 1, 'starttime' => 1700000040, 'endtime' => 1900000020, 'createdby' => 20],
        ] as $row) {
            $connection->insert('sys_redirect', $row + ['pid' => 0, 'createdon' => 1700000000, 'updatedon' => 1700000000, 'createdby' => 1, 'target' => 't3://page?uid=102', 'target_statuscode' => 307, 'redirect_type' => 'default', 'integrity_status' => 'no_conflict']);
        }
    }

    private static function edit(string $uid, string $command = 'edit', string $query = ''): array
    {
        return self::request('/typo3/record/edit', 'edit%5Bsys_redirect%5D%5B' . $uid . '%5D=' . $command . '&returnUrl=%2Ftypo3%2Fmain' . ($query !== '' ? '&' . $query : ''));
    }

    private static function new(string $type, string $module = ''): array
    {
        return self::edit('0', 'new', ($module !== '' ? 'module=' . $module . '&' : '') . 'defVals%5Bsys_redirect%5D%5Bredirect_type%5D=' . $type);
    }

    public static function scenarios(): \Generator
    {
        $forms = [self::edit('0', 'new'), self::new('default', 'redirects'), self::new('qrcode', 'qrcodes'), self::new('short_url', 'short_urls'), self::new('unknown')];
        foreach (range(1, 15) as $uid) {
            $forms[] = self::edit((string)$uid);
        }
        foreach (['admin', 'redirects', 'reader', 'below', 'language', 'pages'] as $user) {
            yield 'forms of ' . $user => [self::timed(self::login($user), $forms)];
        }
        yield 'forms without counting' => [self::timed(self::login('admin'), $forms), [], ['SYS' => ['features' => ['redirects.hitCount' => false]]]];
        yield 'forms of modules' => [self::timed(self::login('admin'), [
            self::edit('9', 'edit', 'module=qrcodes'), self::edit('10', 'edit', 'module=short_urls'), self::edit('2', 'edit', 'module=redirects'),
            self::edit('9%2C10'), self::edit('9', 'edit', 'columnsOnly%5Bsys_redirect%5D%5B0%5D=target'), self::edit('100', 'new', 'defVals%5Bsys_redirect%5D%5Bsource_host%5D=second.example&defVals%5Bsys_redirect%5D%5Bsource_path%5D=%22%3E%3Cscript%3E'),
        ])];
        foreach (['admin', 'redirects'] as $user) {
            yield 'lists of ' . $user => [self::timed(self::login($user), [
                self::request('/typo3/module/content/records', 'id=0'), self::request('/typo3/module/content/records', 'id=100&table=sys_redirect'),
                self::request('/typo3/record/info', 'table=sys_redirect&uid=2'), self::request('/typo3/record/info', 'table=sys_redirect&uid=4'), self::request('/typo3/record/history', 'element=sys_redirect%3A2'),
            ])];
        }
    }

    protected static function verify(\stdClass $scenarios): void
    {
        $body = static fn(string $scenario, int $step): string => $scenarios->{$scenario}->steps[$step + 4]->response->body;
        self::achieved(str_contains($body('forms of admin', 13), '<typo3-qrcode '), 'an existing QR code');
        self::achieved(str_contains($body('forms of admin', 3), 'short-url-generator.js') && str_contains($body('forms of admin', 14), 'typo3-copy-to-clipboard'), 'new and existing short URLs');
        self::achieved(str_contains($body('forms of admin', 5), 'form-engine-evaluation.js'), 'the script of the evaluation');
        self::achieved(str_contains($body('forms of admin', 0), 'third.example') && !str_contains($body('forms of redirects', 0), 'third.example'), 'only hosts of the user are suggested');
        self::achieved(!str_contains($body('forms of redirects', 7), '/foreign-host') && str_contains($body('forms of redirects', 6), '/old'), 'redirects of other hosts cannot be opened');
        self::achieved(str_contains($body('forms of admin', 5), 'hitcount') && !str_contains($body('forms without counting', 5), 'hitcount'), 'hits are only shown with the feature');
    }
}
