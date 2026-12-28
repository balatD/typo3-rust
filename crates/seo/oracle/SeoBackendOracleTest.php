<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Backend\CodeEditor\CodeEditor;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/../../backend/oracle/BackendModulesOracleTest.php';

/**
 * Records what EXT:seo adds to the backend: its fields in the page properties, saving them, and its
 * lists of fields in the status module.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/seo/oracle/SeoBackendOracleTest.php
 */
final class SeoBackendOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = '../../../seo/tests/fixtures/backend.json';

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'info', 'filelist', 'rte_ckeditor', 'seo'];

    protected array $testExtensionsToLoad = [];

    private const FIELDS = ['seo_title', 'no_index', 'no_follow', 'canonical_link', 'sitemap_changefreq', 'sitemap_priority', 'og_title', 'og_description', 'og_image', 'twitter_title', 'twitter_description', 'twitter_image', 'twitter_card'];

    protected function setUp(): void
    {
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        $connection->executeStatement(\TYPO3\CMS\RustOracle\Schema\SqlOfTheSystem::statement("UPDATE be_groups SET groupMods = groupMods || ',content_status,web_info_overview'"));
        $connection->update('pages', [
            'seo_title' => 'SEO <b>"title"</b> & more', 'description' => 'D <i>', 'canonical_link' => 't3://page?uid=1 - - "A title"',
            'sitemap_changefreq' => 'daily', 'sitemap_priority' => '0.7', 'og_title' => 'OG <b>', 'og_description' => "Two\nlines <b>",
            'twitter_title' => 'X <b>', 'twitter_description' => '"X"', 'twitter_card' => 'summary_large_image', 'no_follow' => 1,
        ], ['uid' => 2]);
        $connection->update('pages', ['no_index' => 1, 'canonical_link' => 'https://example.org/', 'sitemap_changefreq' => 'unknown'], ['uid' => 4]);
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
        $tables = parent::observedTables();
        $columns = implode(', ', ['uid', 'title', 'description', 'sys_language_uid', 'l10n_parent', 'l10n_state', ...self::FIELDS]);
        $tables['pages'] = $connection->executeQuery('SELECT ' . $columns . ' FROM pages ORDER BY uid')->fetchAllAssociative();
        $tables['sys_history'] = $connection->executeQuery('SELECT uid, actiontype, tablename, recuid, history_data FROM sys_history ORDER BY uid')->fetchAllAssociative();
        // Each request in a second of its own: one shows the errors all requests of its second logged
        time_sleep_until(floor(microtime(true)) + 1);
        return $tables;
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $headers = ['headers' => ['Referer' => $https . '/typo3/main']];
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
        ];
        $url = static fn(int $page, string $command, string $more = ''): string => $https . '/typo3/record/edit?token={token:/typo3/record/edit}&'
            . http_build_query(['edit' => ['pages' => [$page => $command]], 'returnUrl' => '/typo3/module/content/records?id=2']) . $more;
        $edit = static fn(int $page, string $more = ''): array => ['GET', $url($page, 'edit', $more), $headers];
        $save = static fn(int $page, array $fields): array => [
            'POST',
            $url($page, 'edit'),
            $headers + ['body' => ['data' => ['pages' => [$page => $fields]], 'closeDoc' => '0', 'doSave' => '1', '_savedok' => '1']],
        ];
        $overview = static fn(string $query): array => ['GET', $https . '/typo3/module/web/info/overview?token={token:/typo3/module/web/info/overview}&' . $query, $headers];
        $all = [
            $edit(1),
            $edit(2),
            // Without index there is no canonical link
            $edit(4),
            ['GET', $url(2, 'new'), $headers],
            // Only the fields of the pencil in the status module
            $edit(2, '&columnsOnly%5Bpages%5D%5B0%5D=seo_title&columnsOnly%5Bpages%5D%5B1%5D=canonical_link&columnsOnly%5Bpages%5D%5B2%5D=no_index'),
            $overview('id=1&depth=1&pages=seo'),
            $overview('id=2&depth=1&pages=social_media'),
        ];
        $changes = [
            $save(1, ['seo_title' => '  New <b>title</b> ', 'no_index' => '1', 'no_follow' => '1', 'canonical_link' => 'javascript:alert(1)', 'sitemap_changefreq' => 'weekly', 'sitemap_priority' => '1.0']),
            $save(1, ['no_index' => '0', 'canonical_link' => 't3://page?uid=2', 'sitemap_changefreq' => 'sometimes', 'sitemap_priority' => '7']),
            $save(1, ['og_title' => str_repeat('o', 300), 'og_description' => " A\r\nB ", 'twitter_title' => 'T', 'twitter_description' => '<script>', 'twitter_card' => 'other']),
            $save(1, ['og_title' => '', 'twitter_card' => 'summary', 'sitemap_priority' => '0.0', 'sitemap_changefreq' => '']),
        ];
        // Only pages, addresses and records are allowed
        $links = array_map(static fn(string $link): array => $save(1, ['canonical_link' => $link]), [
            'https://example.org/?a=1&b=2#c', '//example.org/', 'JavaScript:alert(1)', 'javascript:alert(\'a@example.org\')', 'data:text/html,<script>', 'mailto:a@example.org', 'a@example.org',
            'tel:123', 'TEL:123', 'T3://page?uid=2', 't3://unknown?uid=2', 't3://email?email=a@example.org', 't3://record?identifier=news&uid=1', 'record:news:tt_content:1', 'other:', '2', 'example.org/path',
        ]);
        yield 'admin links' => [[...$start('admin'), ...$links]];
        yield 'admin' => [[...$start('admin'), ...$all]];
        yield 'admin saves' => [[...$start('admin'), ...$changes, $edit(1)]];
        yield 'editor without the fields' => [[...$start('editor'), ...$all, ...$changes]];
        yield 'editor with some fields' => [[
            ...$start('editor'),
            [$edit(2)[0], $edit(2)[1], $headers + ['sql' => ["UPDATE be_groups SET non_exclude_fields = 'pages:seo_title,pages:no_index,pages:canonical_link,pages:og_title'"]]],
            $overview('id=1&depth=1&pages=seo'),
            ...$changes,
        ]];
    }
}
