<?php

// Content of the extensions for the tests of the import: elements of the sitepackage, a container with
// children, and news with a list and a detail page. Usage: extensions.php

declare(strict_types=1);

use TYPO3\CMS\Core\Authentication\CommandLineUserAuthentication;
use TYPO3\CMS\Core\Core\Bootstrap;
use TYPO3\CMS\Core\Core\SystemEnvironmentBuilder;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\DataHandling\DataHandler;
use TYPO3\CMS\Core\Utility\GeneralUtility;

putenv('TYPO3_PATH_ROOT=/app/public');
$classLoader = require '/app/vendor/autoload.php';
SystemEnvironmentBuilder::run(0, SystemEnvironmentBuilder::REQUESTTYPE_CLI);
$container = Bootstrap::init($classLoader);
Bootstrap::initializeBackendUser(CommandLineUserAuthentication::class);
Bootstrap::initializeBackendAuthentication();
$GLOBALS['LANG'] = $container->get(\TYPO3\CMS\Core\Localization\LanguageServiceFactory::class)->create('en');

function save(array $data): DataHandler
{
    $handler = GeneralUtility::makeInstance(DataHandler::class);
    $handler->start($data, []);
    $handler->process_datamap();
    if ($handler->errorLog !== []) {
        throw new RuntimeException(implode("\n", $handler->errorLog));
    }
    return $handler;
}

$pool = GeneralUtility::makeInstance(ConnectionPool::class);
$root = (int)$pool->getConnectionForTable('pages')->select(['uid'], 'pages', ['slug' => '/', 'sys_language_uid' => 0, 'is_siteroot' => 1])->fetchOne();
$page = static fn(string $title, string $slug, int $type = 1): array => ['pid' => $root, 'title' => $title, 'slug' => $slug, 'doktype' => $type, 'hidden' => 0];
$ids = save(['pages' => [
    'NEWelements' => $page('Elements', '/elements'),
    'NEWnews' => $page('News', '/news'),
    'NEWdetail' => $page('News detail', '/news-detail'),
    'NEWmixed' => $page('Mixed', '/mixed'),
    'NEWfolder' => $page('News records', '/news-records', 254),
]])->substNEWwithIDs;
[$elements, $news, $detail, $mixed, $folder] = array_map(static fn(string $name): int => $ids['NEW' . $name], ['elements', 'news', 'detail', 'mixed', 'folder']);
$element = static fn(int $pid, string $type, string $header, array $more = []): array => $more + ['pid' => $pid, 'CType' => $type, 'header' => $header, 'colPos' => 0, 'bodytext' => "One\nTwo"];
$ids = save(['tt_content' => [
    'NEW1' => $element($elements, 'sitepackage_teaser', 'A teaser', ['tx_sitepackage_link_text' => 'More', 'header_link' => 't3://page?uid=' . $news]),
    'NEW2' => $element($mixed, 'text', 'Before the cards'),
    'NEW3' => $element($mixed, 'sitepackage_cards', 'Cards', ['pid' => '-NEW2']),
    'NEW4' => $element($mixed, 'sitepackage_hero', 'Hero', ['pid' => '-NEW3']),
    'NEW5' => $element($mixed, 'text', 'After the hero', ['pid' => '-NEW4']),
    'NEW6' => $element($mixed, 'sitepackage_columns', 'Columns', ['pid' => '-NEW5']),
    'NEW7' => $element($news, 'text', 'Our news'),
    'NEW8' => $element($news, 'news_newsliststicky', 'List', ['pid' => '-NEW7', 'pages' => (string)$folder]),
    'NEW9' => $element($detail, 'news_newsdetail', 'Detail'),
]])->substNEWwithIDs;
save(['tt_content' => [
    'NEWa' => $element($mixed, 'text', 'In the left column', ['colPos' => 201, 'tx_container_parent' => $ids['NEW6']]),
    'NEWb' => $element($mixed, 'sitepackage_hero', 'In the right column', ['colPos' => 202, 'tx_container_parent' => $ids['NEW6']]),
]]);
foreach (['First', 'Second'] as $index => $title) {
    save(['tx_news_domain_model_news' => ['NEW' . $index => ['pid' => $folder, 'title' => $title . ' news', 'teaser' => 'Teaser', 'bodytext' => 'Text', 'datetime' => 1700000000 + $index, 'path_segment' => strtolower($title)]]]);
}
