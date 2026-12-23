<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Core\SystemEnvironmentBuilder;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Http\NormalizedParams;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Localization\LanguageServiceFactory;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Impexp\Exception\ImportFailedException;
use TYPO3\CMS\Impexp\Import;

require_once __DIR__ . '/FormEngineFilesOracleTest.php';

/**
 * Records editing a website built with the default theme (EXT:theme_camino with the content of
 * its distribution, a site with the set `typo3/theme-camino`): the Page module with the backend
 * layouts and content previews of the theme, the new content element wizard, the forms of all
 * its content types with their list items, page properties, slug suggestions, moving and copying
 * content between columns with allowed content types, and the conditions, imports and constants
 * of page TSconfig, for an administrator and an editor of the site.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/CaminoOracleTest.php
 */
final class CaminoOracleTest extends FormEngineFilesOracleTest
{
    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'rte_ckeditor', 'filelist', 'setup', 'impexp', 'theme_camino'];

    protected const FIXTURE = 'camino.json';

    protected const SITE = 'camino';

    protected const OBSERVED_TABLES = parent::OBSERVED_TABLES + [
        'pages' => ['*', 'uid'],
        'tx_themecamino_list_item' => ['*', 'uid'],
    ];

    /**
     * The files of the export are named after their SHA1.
     */
    private const EXPORTED_FILES = 'typo3/sysext/theme_camino/Initialisation/data.xml.files/';

    /**
     * Page TSconfig of the scenarios "conditions": what matches changes a label.
     */
    private const CONDITIONS = [
        1 => <<<'TSCONFIG'
            TCEFORM.tt_content.header.label = root
            TCEFORM.tt_content.subheader.label = {$camino.colorScheme} {$unknown}
            [backend.user.isAdmin]
              TCEFORM.tt_content.header.label := appendString( admin)
            [ELSE]
              TCEFORM.tt_content.header.label := appendString( no-admin)
            [END]
            [2 in backend.user.userGroupIds || 1 in backend.user.userGroupIds]
              TCEFORM.tt_content.header.label := appendString( group)
            [END]
            [page["uid"] == 6]
              TCEFORM.tt_content.header.label := appendString( page-6)
            [END]
            [tree.level > 1]
              TCEFORM.tt_content.header.label := appendString( level-2)
            [END]
            [6 in tree.rootLineIds]
              TCEFORM.tt_content.header.label := appendString( below-6)
            [END]
            [1 in tree.rootLineParentIds]
              TCEFORM.tt_content.header.label := appendString( parent-1)
            [END]
            [tree.pagelayout == "pagets__CaminoContentpage"]
              TCEFORM.tt_content.header.label := appendString( contentpage)
            [END]
            [site("identifier") == "camino" && site("rootPageId") == 1]
              TCEFORM.tt_content.header.label := appendString( site)
            [END]
            ["{$camino.colorScheme}" == "theme-ocean-breeze"]
              TCEFORM.tt_content.header.label := appendString( ocean)
            [END]
            [applicationContext == "Testing" || like(applicationContext, "Production*")]
              TCEFORM.tt_content.header.label := appendString( context)
            [END]
            [request.getQueryParams()]
              TCEFORM.tt_content.header.label := appendString( request)
            [END]
            [this is no expression]
              TCEFORM.tt_content.header.label := appendString( invalid)
            [END]
            @import 'EXT:theme_camino/Configuration/BackendLayouts/CaminoContent*.tsconfig'
            TSCONFIG,
        6 => "[traverse(page, 'title') == 'Packing List']\nTCEFORM.tt_content.header.label := appendString( packing)\n[GLOBAL]\nTCEFORM.tt_content.tx_themecamino_header_style.disabled = 1",
    ];

    private const SUFFIX = ['Suffix' => ['type' => 'PageType', 'default' => '.html', 'map' => ['.html' => 0]]];

    private const SITE_TSCONFIG = "TCEFORM.tt_content.image.label = {\$camino.colorScheme} of the site\nTCEFORM.tt_content.tx_themecamino_link.label = site";

    protected function provideInstance(): void
    {
        $this->importCSVDataSet(__DIR__ . '/CaminoFixtures/users.csv');
        $this->writeSiteConfiguration(
            self::SITE,
            $this->buildSiteConfiguration(1, '/') + ($this->is('suffix') ? ['routeEnhancers' => self::SUFFIX] : []),
            [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
            ],
            [],
            ['typo3/theme-camino'],
        );
        foreach ($this->siteFiles() as $file => $content) {
            file_put_contents($this->instancePath . '/typo3conf/sites/' . self::SITE . '/' . $file, $content);
        }
        $this->get(CacheManager::class)->flushCaches();
        GeneralUtility::rmdir($this->instancePath . '/fileadmin', true);
        GeneralUtility::rmdir($this->instancePath . '/typo3temp/assets/_processed_', true);
        GeneralUtility::mkdir_deep($this->instancePath . '/fileadmin/camino');

        $user = $this->setUpBackendUser(1);
        $GLOBALS['LANG'] = $this->get(LanguageServiceFactory::class)->createFromUserPreferences($user);
        $request = (new ServerRequest('https://localhost/typo3/'))->withAttribute('applicationType', SystemEnvironmentBuilder::REQUESTTYPE_BE);
        $GLOBALS['TYPO3_REQUEST'] = $request->withAttribute('normalizedParams', NormalizedParams::createFromRequest($request));
        $import = GeneralUtility::makeInstance(Import::class);
        $import->setPid(0);
        $import->setForceAllUids(true);
        $import->loadFile('EXT:theme_camino/Initialisation/data.xml');
        try {
            $import->importData();
        } catch (ImportFailedException) {
            // the files get the next uids: all else is imported with the uids of the export
        }
        self::assertSame(['Forcing uids of sys_file records is not supported! They will be imported as new records!'], $import->getErrorLog());
        unset($GLOBALS['TYPO3_REQUEST']);

        $this->touchFiles();
        $connectionPool = $this->get(ConnectionPool::class);
        $connectionPool->getConnectionForTable('sys_file')->executeStatement('UPDATE sys_file SET modification_date = ' . self::MTIME);
        $connection = $connectionPool->getConnectionForTable('pages');
        $connection->executeStatement('UPDATE pages SET perms_userid = 1, perms_groupid = 1, perms_user = 31, perms_group = 27, perms_everybody = 0');
        foreach (['sys_log', 'sys_history', 'be_sessions'] as $table) {
            $connectionPool->getConnectionForTable($table)->truncate($table);
            $connection->executeStatement('DELETE FROM sqlite_sequence WHERE name = ' . $connection->quote($table));
        }
        if ($this->is('previews')) {
            $connection->executeStatement('UPDATE pages SET perms_everybody = 27');
            $this->provideDifficultContent();
        }
        if ($this->is('conditions')) {
            foreach (self::CONDITIONS as $page => $tsConfig) {
                $connection->update('pages', ['TSconfig' => $tsConfig], ['uid' => $page]);
            }
            $connection->update('pages', ['tsconfig_includes' => 'EXT:theme_camino/Configuration/page.tsconfig,EXT:theme_camino/Configuration/missing.tsconfig'], ['uid' => 5]);
            $connection->update('be_users', ['TSconfig' => 'page.TCEFORM.tt_content.tx_themecamino_link_label.label = of the user'], ['uid' => 1]);
        }
    }

    private function is(string $scenario): bool
    {
        return str_ends_with((string)$this->dataName(), $scenario);
    }

    /**
     * Content the previews have to deal with: markup and files that must not get through, hidden
     * children and links to pages that are not there.
     */
    private function provideDifficultContent(): void
    {
        $update = fn(string $table, int $uid, array $fields) => $this->get(ConnectionPool::class)->getConnectionForTable($table)->update($table, $fields, ['uid' => $uid]);
        $update('tt_content', 35, ['bodytext' => '<p>Text<br onclick="alert(1)"><sub onmouseover="alert(2)" class="sub">sub</sub><sup><a href="javascript:alert(3)">sup</a></sup></p><script>alert(4)</script><img src="x" onerror="alert(5)">&lt;b&gt;']);
        $update('tt_content', 21, ['tx_themecamino_link' => 't3://page?uid=999', 'tx_themecamino_link_label' => '<b>No page</b>']);
        $update('tt_content', 40, ['tx_themecamino_link' => 't3://page?uid=current#40', 'tx_themecamino_link_config' => '0', 'tx_themecamino_link_icon' => 'mail']);
        $update('tx_themecamino_list_item', 13, ['hidden' => 1]);
        $update('tx_themecamino_list_item', 14, ['link' => 't3://page?uid=4']);
        $update('tx_themecamino_list_item', 8, ['link' => 'mailto:somebody@example.com']);
        $update('tx_themecamino_list_item', 4, ['link' => 't3://file?uid=2']);
        $update('tx_themecamino_list_item', 7, ['link' => 't3://page?uid=5', 'deleted' => 1]);
        $update('pages', 4, ['hidden' => 1]);
        $update('sys_file_reference', 9, ['hidden' => 1]);
        $update('sys_file_reference', 6, ['alternative' => '"><script>alert(6)</script>', 'title' => 'A title']);
    }

    /**
     * Files of the export are recorded with their path in the repository instead of the content.
     */
    protected function fileSystem(): array
    {
        $entries = parent::fileSystem();
        foreach ($entries as &$entry) {
            if (isset($entry['sha1']) && is_file(ORIGINAL_ROOT . self::EXPORTED_FILES . $entry['sha1'])) {
                unset($entry['content']);
                $entry['source'] = self::EXPORTED_FILES . $entry['sha1'];
            }
        }
        return $entries;
    }

    protected function siteFiles(): array
    {
        $files = parent::siteFiles();
        if ($this->is('conditions')) {
            $files['page.tsconfig'] = self::SITE_TSCONFIG;
            $files['settings.yaml'] = "camino.colorScheme: theme-ocean-breeze\n";
        }
        return $files;
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $query = static fn(array $parameters): string => http_build_query($parameters, '', '&', PHP_QUERY_RFC3986);
        $referer = ['headers' => ['Referer' => $https . '/typo3/main']];
        $module = static fn(string $path, string $queryString, bool $compare = true): array => [
            'GET',
            $https . '/typo3/module' . $path . '?token={token:/typo3/module' . $path . '}&' . $queryString,
            $referer + ['compare' => $compare],
        ];
        $layout = static fn(string $queryString, bool $compare = true): array => $module('/web/layout', $queryString, $compare);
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
            $layout('id=1', false),
        ];
        $returnUrl = static fn(int $id): string => '/typo3/module/web/layout?token={token:/typo3/module/web/layout}&id=' . $id;
        $edit = static fn(array $parameters, int $returnTo): array => [
            'GET',
            $https . '/typo3/record/edit?token={token:/typo3/record/edit}&' . $query($parameters)
                . '&returnUrl=%2Ftypo3%2Fmodule%2Fweb%2Flayout%3Ftoken%3D{token:/typo3/module/web/layout}%26id%3D' . $returnTo,
            $referer,
        ];
        $form = static fn(string $table, int $uid, int $returnTo): array => $edit(['edit' => [$table => [$uid => 'edit']]], $returnTo);
        // the links of the new content element wizard; a negative pid is the element before
        $new = static fn(string $type, int $colPos, int $pid, int $page): array => $edit([
            'edit' => ['tt_content' => [$pid => 'new']],
            'defVals' => ['tt_content' => ['CType' => $type, 'colPos' => $colPos, 'sys_language_uid' => 0]],
        ], $page);
        $save = static fn(array $data, int $returnTo, array $body = []): array => [
            'POST',
            $https . '{formAction}',
            $referer + ['body' => ['data' => $data] + $body + [
                'returnUrl' => $returnUrl($returnTo),
                'popViewId' => '{popViewId}',
                'closeDoc' => '0',
                'returnNewPageId' => '0',
                '_savedok' => '1',
                'doSave' => '1',
            ]],
        ];
        $follow = ['GET', $https . '{location}', $referer];
        $ajax = static fn(string $path, string $queryString = '', string $method = 'GET', array $body = []): array => [
            $method,
            $https . '/typo3/ajax' . $path . '?token={token:/typo3/ajax' . $path . '}' . ($queryString !== '' ? '&' . $queryString : ''),
            array_filter(['body' => $body]),
        ];
        $child = static fn(string $route, string $objectGroup, array $arguments, ?string $context = null): array => $ajax(
            $route,
            '',
            'POST',
            ['ajax' => $arguments + ['context' => '{context:' . ($context ?? $objectGroup) . '}']],
        );
        $items = static fn(int $page, int|string $uid): string => 'data-' . $page . '-tt_content-' . $uid . '-tx_themecamino_list_elements-tx_themecamino_list_item';
        $images = static fn(int $page, int|string $uid, string $field = 'image'): string => 'data-' . $page . '-tt_content-' . $uid . '-' . $field . '-sys_file_reference';
        $crop = $ajax('/wizard/image-manipulation', '', 'POST', [
            'arguments' => '{imageManipulation:arguments}',
            'signature' => '{imageManipulation:signature}',
        ]);
        $wizard = static fn(string $queryString, int $page): array => [
            'GET',
            $https . '/typo3/record/content/wizard/new?token={token:/typo3/record/content/wizard/new}&' . $queryString
                . '&returnUrl=%2Ftypo3%2Fmodule%2Fweb%2Flayout%3Ftoken%3D{token:/typo3/module/web/layout}%26id%3D' . $page,
        ];
        $process = static fn(array $parameters): array => $ajax('/record/process', $query($parameters));
        $drop = static fn(string $command, int $uid, int $target, int $colPos, int $language = 0): array => $process([
            'cmd' => ['tt_content' => [$uid => [$command => ['action' => 'paste', 'target' => $target, 'update' => ['colPos' => $colPos, 'sys_language_uid' => $language]]]]],
        ]);
        $clipboard = static fn(int $uid, bool $copy): array => $ajax('/context-menu/clipboard', 'CB%5Bel%5D%5Btt_content%7C' . $uid . '%5D=1&CB%5BsetCopyMode%5D=' . ($copy ? '1' : '0'));
        $paste = static fn(int $target, int $colPos): array => $process(['CB' => ['paste' => 'tt_content|' . $target, 'pad' => 'normal', 'update' => ['colPos' => $colPos, 'sys_language_uid' => 0]]]);
        $slug = static fn(string $mode, array $values, array $options): array => $ajax('/record/slug/suggest', '', 'POST', $options + [
            'values' => $values,
            'mode' => $mode,
            'tableName' => 'pages',
            'language' => '0',
            'fieldName' => 'slug',
            'command' => 'edit',
            'recordType' => '1',
            'signature' => '{slugSignature}',
        ]);

        $modules = [
            ...array_map(static fn(int $page): array => $layout('id=' . $page), range(1, 7)),
            $layout('id=1&viewMode=2&language=0'),
            $module('/content/records', 'id=1'),
            $module('/content/records', 'id=5'),
            // the columns with their allowed types, then the wizard without column
            ...array_map(static fn(int $column): array => $wizard('id=1&sys_language_uid=0&colPos=' . $column . '&uid_pid=1', 1), [2, 0, 11, 12, 13, 14, 10]),
            $wizard('id=7&sys_language_uid=0&colPos=1&uid_pid=-9', 7),
            $wizard('id=2&sys_language_uid=0', 2),
        ];

        $forms = [
            // a hero with its image: crops, link, header style
            $form('tt_content', 38, 1),
            $child('/file/reference/details', $images(1, 38), [$images(1, 38) . '-10']),
            $crop,
            $save([
                'tt_content' => [38 => ['header' => 'Walk the Camino', 'subheader' => 'From the port', 'tx_themecamino_link' => 't3://page?uid=6#19', 'tx_themecamino_link_label' => 'Pack', 'tx_themecamino_link_icon' => 'arrow-right', 'tx_themecamino_link_config' => 'inverted', 'tx_themecamino_header_style' => '1', 'image' => '10']],
                'sys_file_reference' => [10 => ['alternative' => 'A pilgrim', 'crop' => '{"default":{"cropArea":{"x":0,"y":0.1,"width":1,"height":0.8},"selectedRatio":"16:9","focusArea":null},"sm":{"cropArea":{"x":0.2,"y":0,"width":0.5,"height":1},"selectedRatio":"4:5","focusArea":null}}']],
            ], 1),
            $follow,
            // the teaser grid with nested list items
            $form('tt_content', 45, 1),
            $child('/record/inline/details', $items(1, 45), [$items(1, 45) . '-1']),
            $child('/record/inline/create', $items(1, 45), [$items(1, 45)]),
            $save([
                'tt_content' => [45 => ['tx_themecamino_list_elements' => '1,{new:tx_themecamino_list_item},2,3']],
                'tx_themecamino_list_item' => [
                    1 => ['header' => 'Changed teaser', 'date' => '2026-02-03T00:00:00Z', 'link' => 'https://typo3.org _blank'],
                    '{new:tx_themecamino_list_item}' => ['pid' => '1', 'category' => 'Port', 'header' => 'New teaser', 'text' => "Two\nlines", 'link' => 't3://page?uid=5', 'link_label' => 'Read'],
                ],
            ], 1, ['uc' => ['inlineView' => ['tt_content' => [45 => ['tx_themecamino_list_item' => ['{new:tx_themecamino_list_item}' => '1']]]]]]),
            $follow,
            $layout('id=1'),
            // the other content types of the distribution
            $form('tt_content', 21, 5),
            $form('tt_content', 36, 3),
            $form('tt_content', 33, 5),
            $save(['tt_content' => [33 => ['header' => 'Teaser', 'bodytext' => '<p>A <strong>rich</strong> teaser</p>', 'frame_class' => 'bg-80']]], 5),
            $follow,
            $form('tt_content', 9, 7),
            $save(['tt_content' => [9 => ['date' => '2026-03-04T00:00:00Z', 'tx_themecamino_link' => '']]], 7),
            $follow,
            $form('tt_content', 11, 7),
            $child('/record/inline/create', $items(7, 11), [$items(7, 11)]),
            $save([
                'tt_content' => [11 => ['tx_themecamino_list_elements' => '{new:tx_themecamino_list_item}']],
                'tx_themecamino_list_item' => ['{new:tx_themecamino_list_item}' => ['pid' => '7', 'link' => 'mailto:elena@example.com', 'link_label' => 'Mail']],
            ], 7),
            $follow,
            $form('tt_content', 39, 1),
            $child('/record/inline/create', $items(1, 39), [$items(1, 39)]),
            $form('tt_content', 48, 1),
            $form('tt_content', 46, 1),
            $save(['tt_content' => [46 => ['bodytext' => '<p>Text with a <a href="t3://page?uid=5">link</a> and <sub>sub</sub></p><h2>Heading</h2>', 'tx_themecamino_link_config' => 'soft', 'header_layout' => '3']]], 1),
            $follow,
            $form('tt_content', 18, 6),
            $save(['tt_content' => [18 => ['imageorient' => '27', 'frame_class' => 'bg-10']]], 6),
            $follow,
            $layout('id=6'),
            $layout('id=7'),
            // changing the type in the form
            $edit(['edit' => ['tt_content' => [37 => 'edit']], 'overrideVals' => ['tt_content' => ['CType' => 'camino_testimonial']]], 3),
        ];

        $creating = [
            $new('camino_hero', 2, 3, 3),
            $child('/file/reference/create', $images(3, '{new:tt_content}'), [$images(3, '{new:tt_content}'), '1'], $images(3, '~')),
            $save([
                'tt_content' => ['{new:tt_content}' => ['pid' => '3', 'CType' => 'camino_hero', 'colPos' => '2', 'sys_language_uid' => '0', 'header' => 'Privacy hero', 'image' => '{new:sys_file_reference}']],
                'sys_file_reference' => ['{new:sys_file_reference}' => ['pid' => '3', 'uid_local' => 'sys_file_1']],
            ], 3),
            $follow,
            $new('camino_textmedia_teaser_grid', 0, -37, 3),
            $child('/record/inline/create', $items(3, '{new:tt_content}'), [$items(3, '{new:tt_content}')], $items(3, '~')),
            $child('/file/reference/create', '', ['data-3-tt_content-{new:tt_content}-tx_themecamino_list_elements-tx_themecamino_list_item-{new:tx_themecamino_list_item}-images-sys_file_reference', '2'], 'data-3-tt_content-~-tx_themecamino_list_elements-tx_themecamino_list_item-~-images-sys_file_reference'),
            $save([
                'tt_content' => ['{new:tt_content}' => ['pid' => '-37', 'CType' => 'camino_textmedia_teaser_grid', 'colPos' => '0', 'sys_language_uid' => '0', 'header' => 'Grid', 'tx_themecamino_list_elements' => '{new:tx_themecamino_list_item}']],
                'tx_themecamino_list_item' => ['{new:tx_themecamino_list_item}' => ['pid' => '3', 'header' => 'Nested', 'images' => '{new:sys_file_reference}']],
                'sys_file_reference' => ['{new:sys_file_reference}' => ['pid' => '3', 'uid_local' => 'sys_file_2']],
            ], 3),
            $follow,
        ];
        $types = [
            'camino_hero_small' => [2, ['header' => 'Small hero', 'header_layout' => '1']],
            'camino_hero_text_only' => [2, ['header' => 'Text hero', 'tx_themecamino_link' => 't3://page?uid=1']],
            'text' => [0, ['header' => 'Text', 'bodytext' => '<p>Text</p>']],
            'textpic' => [0, ['header' => 'Text and image', 'imageorient' => '28']],
            'textmedia' => [0, ['header' => 'Text and media', 'bodytext' => '<p>Media</p>']],
            'camino_textteaser' => [0, ['header' => 'Text teaser', 'bodytext' => '<p>Teaser</p>']],
            'camino_testimonial' => [0, ['header' => 'Somebody', 'subheader' => 'A pilgrim', 'bodytext' => 'Quote']],
            'camino_author' => [0, ['header' => 'An author']],
            'camino_textmedia_teaser' => [1, ['header' => 'Media teaser']],
            'camino_linklist' => [10, ['header' => 'Links']],
            'camino_sociallinks' => [11, ['header' => 'Social links']],
        ];
        foreach ($types as $type => [$colPos, $fields]) {
            $creating[] = $new($type, $colPos, 7, 7);
            $creating[] = $save(['tt_content' => ['{new:tt_content}' => ['pid' => '7', 'CType' => $type, 'colPos' => (string)$colPos, 'sys_language_uid' => '0'] + $fields]], 7);
        }
        $creating = [
            ...$creating,
            $layout('id=7'),
            $layout('id=3'),
            // a type its column does not allow
            $new('camino_linklist', 0, 7, 7),
            $save(['tt_content' => ['{new:tt_content}' => ['pid' => '7', 'CType' => 'camino_linklist', 'colPos' => '0', 'sys_language_uid' => '0', 'header' => 'Not allowed']]], 7),
            // translations with their list items
            $ajax('/wizard/localization/localize', '', 'POST', ['recordType' => 'pages', 'recordUid' => '1', 'data' => ['sourceLanguage' => '0', 'targetLanguage' => '1', 'localizationMode' => 'localize', 'localizationHandler' => 'manual', 'selectedRecordUids' => ['38', '45', '39']]]),
            $layout('id=1&viewMode=2'),
        ];

        $logo = 'data-1-pages-1-tx_themecamino_logo-sys_file_reference';
        $existing = ['pageId' => '6', 'parentPageId' => '1', 'recordId' => '6'];
        $pages = [
            // the logo field is shown on the root page
            $form('pages', 1, 1),
            $child('/file/reference/create', $logo, [$logo, '1']),
            $save([
                'pages' => [1 => ['title' => 'Camino!', 'tx_themecamino_logo' => '{new:sys_file_reference}']],
                'sys_file_reference' => ['{new:sys_file_reference}' => ['pid' => '1', 'uid_local' => 'sys_file_1']],
            ], 1),
            $follow,
            $slug('recreate', ['title' => 'Other'], ['pageId' => '1', 'parentPageId' => '0', 'recordId' => '1']),
            $form('pages', 6, 6),
            $slug('manual', ['manual' => 'Packing & more/List'], $existing),
            $slug('manual', ['manual' => '/faqs'], $existing),
            $slug('recreate', ['title' => 'What to päck?', 'nav_title' => ''], $existing),
            $slug('recreate', ['title' => 'FAQs', 'nav_title' => ''], $existing),
            $slug('auto', ['title' => 'Below itself', 'nav_title' => 'Nav'], $existing),
            $slug('unknown', ['title' => 'x'], $existing),
            $slug('manual', ['manual' => 'x'], ['signature' => str_repeat('0', 40)] + $existing),
            $slug('manual', ['manual' => 'x'], ['recordId' => '5'] + $existing),
            $slug('manual', ['manual' => 'x'], ['recordType' => '4'] + $existing),
            $save(['pages' => [6 => ['backend_layout' => 'pagets__CaminoContentpageSidebar', 'nav_title' => 'Pack']]], 6),
            $follow,
            $layout('id=6'),
            $edit(['edit' => ['pages' => [5 => 'new']]], 5),
            $slug('auto', ['title' => 'A new page', 'nav_title' => ''], ['pageId' => '5', 'parentPageId' => '5', 'recordId' => '{new:pages}', 'command' => 'new']),
            $slug('auto', ['title' => '', 'nav_title' => ''], ['pageId' => '5', 'parentPageId' => '5', 'recordId' => '{new:pages}', 'command' => 'new']),
            $edit(['edit' => ['pages' => [-6 => 'new']]], 5),
            $slug('auto', ['title' => 'FAQs', 'nav_title' => ''], ['pageId' => '1', 'parentPageId' => '1', 'recordId' => '{new:pages}', 'command' => 'new']),
            // a translation
            $ajax('/wizard/localization/localize', '', 'POST', ['recordType' => 'pages', 'recordUid' => '6', 'data' => ['sourceLanguage' => '0', 'targetLanguage' => '1', 'localizationMode' => 'localize']]),
            $form('pages', 8, 6),
            $slug('recreate', ['title' => 'Packliste', 'nav_title' => ''], ['pageId' => '6', 'parentPageId' => '1', 'recordId' => '8', 'language' => '1']),
        ];

        $moving = [
            // allowed and disallowed columns of the layouts of the pages
            $drop('move', 46, -44, 0),
            $drop('move', 44, 1, 2),
            $drop('move', 38, 1, 0),
            $drop('copy', 48, 1, 10),
            $drop('copy', 39, 1, 12),
            $drop('move', 9, 7, 0),
            $drop('copy', 9, 7, 1),
            $drop('copy', 45, 6, 0),
            $drop('move', 33, 7, 0),
            $layout('id=1'),
            $clipboard(45, true),
            $layout('id=5'),
            $paste(5, 0),
            $paste(5, 2),
            $clipboard(12, false),
            $paste(5, 0),
            $paste(5, 2),
            $layout('id=5'),
            $layout('id=6'),
            $process(['cmd' => ['tt_content' => [45 => ['move' => 6]]]]),
            $process(['data' => ['tt_content' => [46 => ['colPos' => '11']]]]),
            $process(['cmd' => ['pages' => [7 => ['copy' => 6]]]]),
        ];

        $previews = [
            $layout('id=1'),
            $layout('id=4'),
            $layout('id=5'),
            $layout('id=6'),
            $form('tt_content', 38, 1),
            $child('/file/reference/create', $images(1, 38), [$images(1, 38), '3']),
        ];

        $suffix = [
            $form('pages', 6, 6),
            $slug('manual', ['manual' => 'Packing'], $existing),
            $edit(['edit' => ['pages' => [5 => 'new']]], 5),
            $slug('auto', ['title' => 'Ä page', 'nav_title' => ''], ['pageId' => '5', 'parentPageId' => '5', 'recordId' => '{new:pages}', 'command' => 'new']),
        ];

        $conditions = [
            $form('tt_content', 38, 1),
            $form('tt_content', 12, 6),
            $form('tt_content', 21, 5),
            $form('tt_content', 36, 3),
        ];

        foreach (['admin', 'editor'] as $user) {
            foreach (['modules' => $modules, 'forms' => $forms, 'creating' => $creating, 'pages' => $pages, 'moving' => $moving, 'conditions' => $conditions] as $name => $steps) {
                yield $user . ' ' . $name => [[...$start($user), ...$steps]];
            }
        }
        yield 'admin previews' => [[...$start('admin'), ...$previews]];
        // an editor without file mounts
        yield 'reader previews' => [[...$start('reader'), ...$previews]];
        yield 'admin suffix' => [[...$start('admin'), ...$suffix]];
    }
}
