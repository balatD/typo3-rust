<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Backend\CodeEditor\CodeEditor;
use TYPO3\CMS\Backend\Module\ModuleInterface;
use TYPO3\CMS\Backend\Routing\Router;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Controller\ErrorPageController;
use TYPO3\CMS\Core\Core\Bootstrap;
use TYPO3\CMS\Core\Core\ClassLoadingInformation;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Core\RequestId;
use TYPO3\CMS\Core\Crypto\PasswordHashing\PasswordHashFactory;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Error\Http\StatusException;
use TYPO3\CMS\Core\Http\Application;
use TYPO3\CMS\Core\Http\MiddlewareStackResolver;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Http\UploadedFile;
use TYPO3\CMS\Core\Imaging\IconRegistry;
use TYPO3\CMS\Core\Package\Cache\PackageDependentCacheIdentifier;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Page\ImportMapFactory;
use TYPO3\CMS\Core\Resource\StorageRepository;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\Framework\FrameworkState;
use TYPO3\TestingFramework\Core\Functional\Framework\Frontend\InternalRequestContext;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records FormEngine with the tables of EXT:styleguide: inline records (1:n, m:n, MM, unique and
 * combination relations, symmetric, nested, translated) with their AJAX routes and saving them,
 * the color, password, UUID and JSON fields, items of the core's `itemsProcFunc` handlers and
 * flex forms with trees, through TYPO3's `Core\Http\Application`, with the database after every
 * request (a table is recorded when it changed since the step before).
 *
 * The placeholders are those of `FormEngineFilesOracleTest`, `{wrongContext:<object group>}` and
 * `{tamperedContext:<object group>}` are the context with another signature and with another
 * configuration.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/FormEngineStyleguideOracleTest.php
 */
final class FormEngineStyleguideOracleTest extends FunctionalTestCase
{
    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF-8'],
        'DE' => ['id' => 1, 'title' => 'Deutsch', 'locale' => 'de_DE.UTF-8'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'rte_ckeditor', 'filelist', 'setup', 'beuser', 'styleguide'];

    protected array $testExtensionsToLoad = ['crates/backend/oracle/StyleguideFixtures/rust_oracle_styleguide'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust styleguide',
        ],
        'GFX' => [
            'processor_enabled' => false,
        ],
    ];

    private const PASSWORD = 'password';

    /**
     * The modification time of the files and folders the scenarios start with.
     */
    private const MTIME = 1767225600;

    private const IMAGES = 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/';

    /**
     * The files of `fileadmin/` the scenarios start with, in the order they are indexed (their
     * `sys_file` uid): content or `@<path below the repository>`.
     */
    private const FILES = [
        'fileadmin/user_upload/image.jpg' => '@' . self::IMAGES . 'file.jpg',
        'fileadmin/user_upload/logo.png' => '@' . self::IMAGES . 'file.png',
        'fileadmin/outside.jpg' => '@' . self::IMAGES . 'file.jpg',
    ];

    private const PERMISSIONS_FLEX = '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sDEF"><language index="lDEF"><field index="allowed"><value index="vDEF">Allowed</value></field><field index="forbidden"><value index="vDEF">Forbidden</value></field><field index="free"><value index="vDEF">Free</value></field><field index="section"><el index="el"><field index="7a8d1b2c3a4f1234567890"><value index="container"><el><field index="input"><value index="vDEF">In a section</value></field></el></value></field></el></field></language></sheet><sheet index="other"><language index="lDEF"><field index="allowed"><value index="vDEF">Forbidden</value></field><field index="free"><value index="vDEF">Free</value></field></language></sheet></data></T3FlexForms>';

    /**
     * The records the scenarios start with; `pid`, `sorting` and the times have defaults.
     */
    private const RECORDS = [
        'pages' => [
            ['uid' => 5, 'pid' => 1, 'title' => 'Show and edit content', 'perms_everybody' => 17],
            ['uid' => 6, 'pid' => 1, 'title' => 'Edit, but not show', 'perms_everybody' => 18],
            ['uid' => 7, 'pid' => 1, 'title' => 'Show and edit page', 'perms_everybody' => 3, 'media' => 1],
            ['uid' => 8, 'pid' => 1, 'title' => 'Locked', 'perms_everybody' => 31, 'editlock' => 1],
            ['uid' => 10, 'pid' => 1, 'title' => 'Branch', 'perms_everybody' => 31],
            ['uid' => 11, 'pid' => 10, 'title' => 'In the branch', 'perms_everybody' => 31],
            ['uid' => 12, 'pid' => 10, 'title' => 'In the branch, not shown', 'perms_everybody' => 18],
            ['uid' => 13, 'pid' => 1, 'title' => 'Branch with a locked page', 'perms_everybody' => 31],
            ['uid' => 14, 'pid' => 13, 'title' => 'Locked in the branch', 'perms_everybody' => 31, 'editlock' => 1],
            ['uid' => 17, 'pid' => 5, 'title' => 'On a page without new pages', 'perms_everybody' => 31],
        ],
        'tx_rustoracle_permissions' => [
            ['uid' => 1, 'title' => 'Record', 'excluded' => 'Excluded', 'allowed' => 'Allowed', 'admin_only' => 'Admin', 'auth' => 'a', 'link_page' => 't3://page?uid=2', 'link_hidden_page' => 't3://page?uid=6', 'link_record' => 't3://record?identifier=staticdata&uid=1', 'link_hidden_record' => 't3://record?identifier=staticdata&uid=3', 'flex' => self::PERMISSIONS_FLEX, 'files' => 2, 'pages' => '7', 'forbidden_children' => '1'],
            ['uid' => 2, 'pid' => 6, 'title' => 'On a page that is not shown'],
            ['uid' => 4, 'pid' => 0, 'title' => 'On the root level', 'files' => 1, 'children' => '12'],
            ['uid' => 3, 'pid' => 5, 'title' => 'On a page without new pages', 'pages' => '17', 'children' => '13'],
            ['uid' => 5, 'title' => 'Datensatz', 'sys_language_uid' => 1, 'l10n_parent' => 1, 'flex' => self::PERMISSIONS_FLEX],
            ['uid' => 6, 'title' => 'Forbidden value', 'auth' => 'b'],
            ['uid' => 7, 'pid' => 7, 'title' => 'On a page without editing content'],
            ['uid' => 8, 'pid' => 7, 'title' => 'Deleted on a page without editing content', 'deleted' => 1],
            ['uid' => 9, 'title' => 'Deleted with a forbidden value', 'auth' => 'b', 'deleted' => 1],
            ['uid' => 10, 'pid' => 10, 'title' => 'On a page that is copied'],
            ['uid' => 11, 'title' => 'Deleted with its child', 'forbidden_children' => '3', 'deleted' => 1],
            ['uid' => 12, 'pid' => 0, 'title' => 'Child on the root level'],
            ['uid' => 13, 'pid' => 5, 'title' => 'Child'],
            ['uid' => 14, 'pid' => 0, 'title' => 'Übersetzung auf der Wurzelebene', 'sys_language_uid' => 1, 'l10n_parent' => 4],
        ],
        'sys_file_reference' => [
            ['uid' => 1, 'pid' => 1, 'uid_local' => 1, 'uid_foreign' => 1, 'tablenames' => 'tt_content', 'fieldname' => 'assets', 'sorting_foreign' => 1],
            ['uid' => 2, 'pid' => 1, 'uid_local' => 2, 'uid_foreign' => 1, 'tablenames' => 'tt_content', 'fieldname' => 'assets', 'sorting_foreign' => 2],
            ['uid' => 3, 'pid' => 1, 'uid_local' => 1, 'uid_foreign' => 2, 'tablenames' => 'tt_content', 'fieldname' => 'assets', 'sorting_foreign' => 1, 'sys_language_uid' => 1, 'l10n_parent' => 1],
            ['uid' => 4, 'uid_local' => 1, 'uid_foreign' => 1, 'tablenames' => 'tx_styleguide_flex', 'fieldname' => 'file_1', 'sorting_foreign' => 1],
            ['uid' => 5, 'uid_local' => 1, 'uid_foreign' => 1, 'tablenames' => 'tx_rustoracle_permissions', 'fieldname' => 'files', 'sorting_foreign' => 1],
            ['uid' => 6, 'uid_local' => 3, 'uid_foreign' => 1, 'tablenames' => 'tx_rustoracle_permissions', 'fieldname' => 'files', 'sorting_foreign' => 2],
            ['uid' => 7, 'pid' => 0, 'uid_local' => 1, 'uid_foreign' => 4, 'tablenames' => 'tx_rustoracle_permissions', 'fieldname' => 'files', 'sorting_foreign' => 1],
            ['uid' => 8, 'pid' => 7, 'uid_local' => 1, 'uid_foreign' => 7, 'tablenames' => 'pages', 'fieldname' => 'media', 'sorting_foreign' => 1],
        ],
        'tx_styleguide_staticdata' => [
            ['uid' => 1, 'value_1' => 'foo'],
            ['uid' => 2, 'value_1' => 'bar'],
            ['uid' => 3, 'pid' => 6, 'value_1' => 'On a page that is not shown'],
        ],
        'tx_styleguide_inline_1n' => [
            ['uid' => 1, 'inline_1' => 3, 'inline_2' => 1],
            ['uid' => 2, 'inline_1' => 1, 'inline_2' => 0, 'sys_language_uid' => 1, 'l10n_parent' => 1, 'l10n_source' => 1],
        ],
        'tx_styleguide_inline_1n_inline_1_child' => [
            ['uid' => 1, 'parentid' => 1, 'parenttable' => 'tx_styleguide_inline_1n', 'input_1' => 'First <child>', 'color_1' => '#FF8700', 'group_db_1' => '1'],
            ['uid' => 2, 'parentid' => 1, 'parenttable' => 'tx_styleguide_inline_1n', 'input_1' => 'Second child', 'disable' => 1],
            ['uid' => 3, 'parentid' => 1, 'parenttable' => 'tx_styleguide_inline_1n', 'input_1' => ''],
            ['uid' => 4, 'parentid' => 2, 'parenttable' => 'tx_styleguide_inline_1n', 'input_1' => 'Erstes Kind', 'sys_language_uid' => 1, 'l10n_parent' => 1, 'l10n_source' => 1],
        ],
        'tx_styleguide_inline_1n_inline_2_child' => [
            ['uid' => 1, 'parentid' => 1, 'parenttable' => 'tx_styleguide_inline_1n', 'input_1' => 'Child of the second field'],
        ],
        'tx_styleguide_inline_1n1n' => [
            ['uid' => 1, 'inline_1' => 1],
        ],
        'tx_styleguide_inline_1n1n_child' => [
            ['uid' => 1, 'parentid' => 1, 'parenttable' => 'tx_styleguide_inline_1n1n', 'inline_1' => 1],
        ],
        'tx_styleguide_inline_1n1n_childchild' => [
            ['uid' => 1, 'parentid' => 1, 'parenttable' => 'tx_styleguide_inline_1n1n_child', 'input_1' => 'Grandchild'],
        ],
        'tx_styleguide_inline_11' => [
            ['uid' => 1, 'inline_1' => 1],
        ],
        'tx_styleguide_inline_11_child' => [
            ['uid' => 1, 'input_1' => 'Only child'],
            ['uid' => 2, 'pid' => 10, 'input_1' => 'On a page that is copied'],
            ['uid' => 3, 'input_1' => 'Deleted with its parent', 'deleted' => 1],
        ],
        'tx_styleguide_inline_1nnol10n' => [
            ['uid' => 1, 'inline_1' => 1],
            ['uid' => 2, 'inline_1' => 0, 'sys_language_uid' => 1, 'l10n_parent' => 1, 'l10n_source' => 1],
        ],
        'tx_styleguide_inline_1nnol10n_child' => [
            ['uid' => 1, 'parentid' => 1, 'parenttable' => 'tx_styleguide_inline_1nnol10n', 'input_1' => 'Child without language'],
        ],
        'tx_styleguide_inline_foreignrecorddefaults' => [
            ['uid' => 1, 'inline_1' => 0],
        ],
        'tx_styleguide_inline_overridechildtca' => [
            ['uid' => 1],
        ],
        'tx_styleguide_inline_expandsingle' => [
            ['uid' => 1, 'inline_1' => 2],
        ],
        'tx_styleguide_inline_expandsingle_child' => [
            ['uid' => 1, 'parentid' => 1, 'parenttable' => 'tx_styleguide_inline_expandsingle', 'input_1' => 'One'],
            ['uid' => 2, 'parentid' => 1, 'parenttable' => 'tx_styleguide_inline_expandsingle', 'input_1' => 'Two'],
        ],
        'tx_styleguide_inline_mm' => [
            ['uid' => 1, 'title' => 'Parent', 'inline_1' => 2],
        ],
        'tx_styleguide_inline_mm_child' => [
            ['uid' => 1, 'title' => 'MM child 1', 'parents' => 1, 'inline_2' => 1],
            ['uid' => 2, 'title' => 'MM child 2', 'parents' => 1],
        ],
        'tx_styleguide_inline_mm_childchild' => [
            ['uid' => 1, 'title' => 'MM grandchild', 'parents' => 1],
        ],
        'tx_styleguide_inline_mm_child_rel' => [
            ['uid_local' => 1, 'uid_foreign' => 2, 'sorting' => 1, 'sorting_foreign' => 1],
            ['uid_local' => 1, 'uid_foreign' => 1, 'sorting' => 2, 'sorting_foreign' => 1],
        ],
        'tx_styleguide_inline_mm_child_childchild_rel' => [
            ['uid_local' => 1, 'uid_foreign' => 1, 'sorting' => 1, 'sorting_foreign' => 1],
        ],
        'tx_styleguide_inline_mn' => [
            ['uid' => 1, 'input_1' => 'Parent 1', 'inline_1' => 2],
            ['uid' => 2, 'input_1' => 'Eltern 1', 'inline_1' => 0, 'sys_language_uid' => 1, 'l10n_parent' => 1, 'l10n_source' => 1],
        ],
        'tx_styleguide_inline_mn_child' => [
            ['uid' => 1, 'input_1' => 'Child 1', 'parents' => 1],
            ['uid' => 2, 'input_1' => 'Child 2', 'parents' => 1],
            ['uid' => 3, 'input_1' => 'Kind 1', 'parents' => 0, 'sys_language_uid' => 1, 'l10n_parent' => 1, 'l10n_source' => 1],
        ],
        'tx_styleguide_inline_mn_mm' => [
            ['uid' => 1, 'parentid' => 1, 'childid' => 2, 'parentsort' => 1, 'childsort' => 1],
            ['uid' => 2, 'parentid' => 1, 'childid' => 1, 'parentsort' => 2, 'childsort' => 1, 'check_1' => 1],
        ],
        'tx_styleguide_inline_mngroup' => [
            ['uid' => 1, 'input_1' => 'Group parent', 'inline_1' => 1],
        ],
        'tx_styleguide_inline_mngroup_child' => [
            ['uid' => 1, 'input_1' => 'Group child 1', 'parents' => 1],
            ['uid' => 2, 'input_1' => 'Group child 2'],
        ],
        'tx_styleguide_inline_mngroup_mm' => [
            ['uid' => 1, 'parentid' => 1, 'childid' => 1, 'parentsort' => 1, 'childsort' => 1],
        ],
        'tx_styleguide_inline_mnsymmetric' => [
            ['uid' => 1, 'input_1' => 'Hotel 1', 'branches' => 2],
            ['uid' => 2, 'input_1' => 'Hotel 2', 'branches' => 1],
            ['uid' => 3, 'input_1' => 'Hotel 3', 'branches' => 1],
        ],
        'tx_styleguide_inline_mnsymmetric_mm' => [
            ['uid' => 1, 'hotelid' => 1, 'branchid' => 2, 'hotelsort' => 1, 'branchsort' => 1],
            ['uid' => 2, 'hotelid' => 3, 'branchid' => 1, 'hotelsort' => 1, 'branchsort' => 2],
        ],
        'tx_styleguide_inline_usecombination' => [
            ['uid' => 1, 'inline_1' => 1],
        ],
        'tx_styleguide_inline_usecombination_child' => [
            ['uid' => 1, 'input_1' => 'Combined 1'],
            ['uid' => 2, 'input_1' => 'Combined 2'],
        ],
        'tx_styleguide_inline_usecombination_mm' => [
            ['uid' => 1, 'select_parent' => 1, 'select_child' => 1],
        ],
        'tx_styleguide_inline_usecombinationbox' => [
            ['uid' => 1, 'inline_1' => 2],
        ],
        'tx_styleguide_inline_usecombinationbox_child' => [
            ['uid' => 1, 'input_1' => 'Boxed 1'],
            ['uid' => 2, 'input_1' => 'Boxed 2'],
        ],
        'tx_styleguide_inline_usecombinationbox_mm' => [
            ['uid' => 1, 'select_parent' => 1, 'select_child' => 1],
            // the combined record does not exist
            ['uid' => 2, 'select_parent' => 1, 'select_child' => 99],
        ],
        'tx_styleguide_inline_usecombinationgroup' => [
            ['uid' => 1, 'inline_1' => 1],
        ],
        'tx_styleguide_inline_usecombinationgroup_child' => [
            ['uid' => 1, 'input_1' => 'Grouped 1'],
            ['uid' => 2, 'input_1' => 'Grouped 2'],
        ],
        'tx_styleguide_inline_usecombinationgroup_mm' => [
            ['uid' => 1, 'group_parent' => 1, 'group_child' => 2],
        ],
        'tx_styleguide_elements_basic' => [
            ['uid' => 1, 'color_1' => '#FF8700', 'color_2' => '#0000FF', 'color_3' => '#00FF00', 'color_5' => '#FF870080', 'password_1' => 'secret', 'password_2' => 'plain', 'json_1' => '{"foo":"bar","list":[1,2.5,"<b>"],"empty":{}}', 'json_2' => '{"read":"only"}', 'uuid_1' => '3f2b1c9e-6f0a-4a57-9d60-0a4ff8a3f001', 'uuid_2' => '3f2b1c9e-6f0a-4a57-9d60-0a4ff8a3f002', 'uuid_3' => '018f0c5e-7b3a-7c1d-8e2f-0a4ff8a3f003'],
        ],
        'tx_styleguide_elements_select' => [
            ['uid' => 1, 'flex_1' => '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sTree"><language index="lDEF"><field index="select_tree_1"><value index="vDEF">2</value></field></language></sheet><sheet index="sMultiplesidebyside"><language index="lDEF"><field index="select_multiplesidebyside_1"><value index="vDEF">1</value></field></language></sheet></data></T3FlexForms>'],
        ],
        'tx_styleguide_flex' => [
            ['uid' => 1, 'flex_1' => '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sConditions"><language index="lDEF"><field index="switch"><value index="vDEF">1</value></field><field index="shown"><value index="vDEF">Shown value</value></field><field index="page"><value index="vDEF">2</value></field><field index="category"><value index="vDEF">1</value></field></language></sheet><sheet index="sSection"><language index="lDEF"><field index="section"><el index="el"><field index="6a8d1b2c3a4f1234567890"><value index="container"><el><field index="choice"><value index="vDEF">1</value></field></el></value></field></el></field></language></sheet></data></T3FlexForms>', 'flex_file_1' => '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sDEF"><language index="lDEF"><field index="input_1"><value index="vDEF">Simple &amp; plain</value></field></language></sheet></data></T3FlexForms>', 'flex_2' => '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sSection"><language index="lDEF"><field index="section_1"><el index="el"><field index="5e8d1b2c3a4f1234567890"><value index="container_1"><el><field index="input_1"><value index="vDEF">In a section</value></field><field index="color_1"><value index="vDEF">#FF0000</value></field></el></value><value index="_TOGGLE">0</value></field><field index="5e8d1b2c3a4f1234567891"><value index="container_2"><el><field index="text_1"><value index="vDEF">Text of the container</value></field></el></value><value index="_TOGGLE">1</value></field></el></field></language></sheet></data></T3FlexForms>', 'flex_3' => '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sInline"><language index="lDEF"><field index="inline_1"><value index="vDEF">1</value></field></language></sheet></data></T3FlexForms>', 'flex_6' => '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sInline"><language index="lDEF"><field index="file_1"><value index="vDEF">1</value></field></language></sheet></data></T3FlexForms>'],
        ],
        'tx_styleguide_flex_flex_3_inline_1_child' => [
            ['uid' => 1, 'parentid' => 1, 'parenttable' => 'tx_styleguide_flex', 'input_1' => 'Child in a flex form'],
        ],
    ];

    /**
     * The tables written after every request, with the columns and order they are compared in.
     */
    private const OBSERVED_TABLES = [
        'be_sessions' => ['*', 'ses_id'],
        'be_users' => ['uid, username, lastlogin, uc, user_settings', 'uid'],
        'sys_log' => ['*', 'uid'],
        'sys_registry' => ['*', 'uid'],
        'sys_lockedrecords' => ['*', 'uid'],
        'sys_history' => ['*', 'uid'],
        'sys_refindex' => ['*', 'hash'],
        'tt_content' => ['*', 'uid'],
        'sys_file_reference' => ['*', 'uid'],
    ];

    private static array $environment = [];
    private static string $languageDomainCacheBust = '';
    private static array $scenarios = [];
    private int $scenarioStart = 0;

    /**
     * The rows of the observed tables after the step before.
     */
    private array $observed = [];

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $query = static fn(array $parameters): string => http_build_query($parameters, '', '&', PHP_QUERY_RFC3986);
        $login = static fn(string $username): array => ['POST', $https . '/typo3/login?loginProvider=1433416747', ['body' => [
            'login_status' => 'login',
            'username' => $username,
            'p_field' => '',
            'userident' => self::PASSWORD,
            'loginRefresh' => '',
            '__RequestToken' => '{requestToken}',
            'commandLI' => '',
        ]]];
        $loginPage = ['GET', $https . '/typo3/login', ['compare' => false]];
        $main = ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login'], 'compare' => false]];
        $layout = static fn(string $queryString, bool $compare = true): array => [
            'GET',
            $https . '/typo3/module/web/layout?token={token:/typo3/module/web/layout}&' . $queryString,
            ['headers' => ['Referer' => $https . '/typo3/main'], 'compare' => $compare],
        ];
        $returnUrl = static fn(int $id): string => '/typo3/module/web/layout?token={token:/typo3/module/web/layout}&id=' . $id;
        // what the edit links of the Page module point to
        $edit = static fn(string $queryString, int $returnTo = 1): array => [
            'GET',
            $https . '/typo3/record/edit?token={token:/typo3/record/edit}&' . $queryString
                . '&returnUrl=%2Ftypo3%2Fmodule%2Fweb%2Flayout%3Ftoken%3D{token:/typo3/module/web/layout}%26id%3D' . $returnTo,
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $follow = ['GET', $https . '{location}', ['headers' => ['Referer' => $https . '/typo3/main']]];
        // a submission of the latest form with its hidden fields and the fields given
        $submit = static fn(array $body, int $returnTo = 1): array => [
            'POST',
            $https . '{formAction}',
            ['headers' => ['Referer' => $https . '/typo3/main'], 'body' => $body + [
                'returnUrl' => $returnUrl($returnTo),
                'popViewId' => '{popViewId}',
                'closeDoc' => '0',
                'returnNewPageId' => '0',
            ]],
        ];
        $start = static fn(string $username): array => [$loginPage, $login($username), $main, $layout('id=1', false)];
        $ajax = static fn(string $path, string $queryString = '', string $method = 'GET', array $body = [], array $files = []): array => [
            $method,
            $https . '/typo3/ajax' . $path . '?token={token:/typo3/ajax' . $path . '}' . ($queryString !== '' ? '&' . $queryString : ''),
            array_filter(['body' => $body, 'files' => $files]),
        ];
        // the AJAX routes of file references as `AjaxDispatcher` posts them
        $reference = static fn(string $action, string $objectGroup, array $arguments): array => $ajax(
            '/file/reference/' . $action,
            '',
            'POST',
            ['ajax' => $arguments + ['context' => '{context:' . $objectGroup . '}']],
        );
        // the AJAX routes of inline records as `AjaxDispatcher` posts them
        $inline = static fn(string $action, string $objectGroup, array $arguments): array => $ajax(
            '/record/inline/' . $action,
            '',
            'POST',
            ['ajax' => $arguments + ['context' => '{context:' . $objectGroup . '}']],
        );
        $form = static fn(string $table, int|string $uid, string $more = ''): array => $edit('edit%5B' . $table . '%5D%5B' . $uid . '%5D=edit' . $more, 2);
        $save = static fn(array $body): array => $submit($body + ['_savedok' => '1', 'doSave' => '1'], 2);
        $group = static fn(string $parent, string $field, string $child, int|string $uid = 1, int $pid = 2): string => 'data-' . $pid . '-tx_styleguide_inline_' . $parent . '-' . $uid . '-' . $field . '-tx_styleguide_inline_' . $child;
        $t = static fn(string $table): string => 'tx_styleguide_inline_' . $table;

        $oneToMany = $group('1n', 'inline_1', '1n_inline_1_child');
        $second = $group('1n', 'inline_2', '1n_inline_2_child');
        $oneToManySteps = [
            $form($t('1n'), 1),
            $inline('details', $oneToMany, [$oneToMany . '-1']),
            $inline('expandcollapse', $oneToMany, [$oneToMany . '-1', '1', '']),
            $inline('expandcollapse', $oneToMany, [$oneToMany . '-2', '2,3', '1']),
            $form($t('1n'), 1),
            $inline('create', $oneToMany, [$oneToMany]),
            $inline('create', $oneToMany, [$oneToMany . '-1']),
            // the new record is sorted between the others, one is deleted, both states are expanded
            $save([
                'data' => [
                    $t('1n') => ['1' => ['inline_1' => '3,{new:tx_styleguide_inline_1n_inline_1_child},1']],
                    $t('1n_inline_1_child') => [
                        '{new:tx_styleguide_inline_1n_inline_1_child}' => ['pid' => '2', 'input_1' => 'Created', 'color_1' => '#0000FF', 'disable' => '0'],
                        '1' => ['disable' => '1'],
                    ],
                ],
                'cmd' => [$t('1n_inline_1_child') => ['2' => ['delete' => '1']]],
                'uc' => ['inlineView' => [$t('1n') => ['1' => [$t('1n_inline_1_child') => ['{new:tx_styleguide_inline_1n_inline_1_child}' => '1']]]]],
            ]),
            $follow,
            $inline('create', $second, [$second]),
            $save(['data' => [
                $t('1n') => ['1' => ['inline_2' => '1,{new:tx_styleguide_inline_1n_inline_2_child}']],
                $t('1n_inline_2_child') => ['{new:tx_styleguide_inline_1n_inline_2_child}' => ['pid' => '2', 'input_1' => 'Another']],
            ]]),
            $follow,
        ];
        $new = $edit('edit%5Btx_styleguide_inline_1n%5D%5B2%5D=new', 2);
        $translated = $group('1n', 'inline_1', '1n_inline_1_child', 2);
        $translatedMn = $group('mn', 'inline_1', 'mn_mm', 2);
        $assets = 'data-1-tt_content-2-assets-sys_file_reference';
        $translatedSteps = [
            $form($t('1n'), 2),
            $inline('synchronizelocalize', $translated, [$translated, '2']),
            $inline('synchronizelocalize', $translated, [$translated, 'localize']),
            $form($t('1n'), 2),
            $inline('synchronizelocalize', $translated, [$translated, 'synchronize']),
            $inline('create', $translated, [$translated]),
            $form($t('1nnol10n'), 2),
            $form($t('mn'), 2),
            $inline('synchronizelocalize', $translatedMn, [$translatedMn, 'synchronize']),
            $form($t('mn'), 2),
            $edit('edit%5Btt_content%5D%5B2%5D=edit'),
            $reference('synchronizelocalize', $assets, [$assets, '2']),
            $reference('synchronizelocalize', $assets, [$assets, 'synchronize']),
            $edit('edit%5Btt_content%5D%5B2%5D=edit'),
        ];

        $nested = $group('1n1n', 'inline_1', '1n1n_child');
        $nestedInner = $nested . '-1-inline_1-tx_styleguide_inline_1n1n_childchild';
        $mn = $group('mn', 'inline_1', 'mn_mm');
        $mnGroup = $group('mngroup', 'inline_1', 'mngroup_mm');
        $mm = $group('mm', 'inline_1', 'mm_child');
        $mmInner = $mm . '-1-inline_2-tx_styleguide_inline_mm_childchild';
        $combination = $group('usecombination', 'inline_1', 'usecombination_mm');
        $combinationBox = $group('usecombinationbox', 'inline_1', 'usecombinationbox_mm');
        $combinationGroup = $group('usecombinationgroup', 'inline_1', 'usecombinationgroup_mm');
        $symmetric = $group('mnsymmetric', 'branches', 'mnsymmetric_mm');
        $defaults = $group('foreignrecorddefaults', 'inline_1', 'foreignrecorddefaults_child');
        $override = $group('overridechildtca', 'inline_1', 'overridechildtca_child');
        $expandSingle = $group('expandsingle', 'inline_1', 'expandsingle_child');
        $relationSteps = [
            // m:n with an intermediate table
            $form($t('mn'), 1),
            $inline('details', $mn, [$mn . '-1']),
            $inline('create', $mn, [$mn]),
            $save(['data' => [
                $t('mn') => ['1' => ['inline_1' => '2,{new:tx_styleguide_inline_mn_mm},1']],
                $t('mn_mm') => ['{new:tx_styleguide_inline_mn_mm}' => ['pid' => '2', 'childid' => '1', 'check_1' => '1']],
            ]]),
            $follow,
            // a unique selector of type group
            $form($t('mngroup'), 1),
            $inline('create', $mnGroup, [$mnGroup, '2']),
            $save(['data' => [
                $t('mngroup') => ['1' => ['inline_1' => '1,{new:tx_styleguide_inline_mngroup_mm}']],
                $t('mngroup_mm') => ['{new:tx_styleguide_inline_mngroup_mm}' => ['pid' => '2', 'childid' => '2']],
            ]]),
            $follow,
            // MM relations from both sides
            $form($t('mm'), 1),
            $inline('details', $mm, [$mm . '-1']),
            $inline('expandcollapse', $mm, [$mm . '-1', '1', '']),
            $form($t('mm'), 1),
            $inline('details', $mmInner, [$mmInner . '-1']),
            $inline('expandcollapse', $mmInner, [$mmInner . '-1', '1', '']),
            $save(['data' => [$t('mm') => ['1' => ['inline_1' => '1,2']]]]),
            $form($t('mm_child'), 1),
            // the intermediate record with the record it combines
            $form($t('usecombination'), 1),
            $inline('create', $combination, [$combination, '2']),
            $inline('create', $combination, [$combination]),
            $save(['data' => [
                $t('usecombination') => ['1' => ['inline_1' => '1,{new:tx_styleguide_inline_usecombination_mm}']],
                $t('usecombination_mm') => ['{new:tx_styleguide_inline_usecombination_mm}' => ['pid' => '2', 'select_child' => '{new:tx_styleguide_inline_usecombination_child}']],
                $t('usecombination_child') => ['{new:tx_styleguide_inline_usecombination_child}' => ['pid' => '2', 'input_1' => 'Created with the relation'], '1' => ['input_1' => 'Combined 1, changed']],
            ]]),
            $follow,
            $form($t('usecombinationbox'), 1),
            $inline('create', $combinationBox, [$combinationBox, '2']),
            $form($t('usecombinationgroup'), 1),
            $inline('details', $combinationGroup, [$combinationGroup . '-1']),
            $inline('create', $combinationGroup, [$combinationGroup, '1']),
            // a relation seen from both sides
            $form($t('mnsymmetric'), 1),
            $form($t('mnsymmetric'), 2),
            $inline('details', $symmetric, [$symmetric . '-2']),
            $save(['data' => [$t('mnsymmetric') => ['2' => ['branches' => '1']]]]),
            $form($t('mnsymmetric'), 1),
            $save(['data' => [$t('mnsymmetric') => ['1' => ['branches' => '2,1']]]]),
            $follow,
        ];
        $otherSteps = [
            // nested relations, with flex forms in the child
            $form($t('1n1n'), 1),
            $inline('details', $nested, [$nested . '-1']),
            $inline('create', $nestedInner, [$nestedInner]),
            $inline('details', $nestedInner, [$nestedInner . '-1']),
            $inline('expandcollapse', $nested, [$nested . '-1', '1', '']),
            $inline('expandcollapse', $nestedInner, [$nestedInner . '-1', '1', '']),
            $form($t('1n1n'), 1),
            $form($t('11'), 1),
            $form($t('1nnol10n'), 1),
            $form($t('foreignrecorddefaults'), 1),
            $inline('create', $defaults, [$defaults]),
            $form($t('overridechildtca'), 1),
            $inline('create', $override, [$override]),
            $form($t('expandsingle'), 1),
            $inline('create', $expandSingle, [$expandSingle]),
            $inline('details', $expandSingle, [$expandSingle . '-99']),
            $new,
            // `~` stands for the NEW id of the parent
            $ajax('/record/inline/create', '', 'POST', ['ajax' => [
                $group('1n', 'inline_1', '1n_inline_1_child', '{new:tx_styleguide_inline_1n}'),
                'context' => '{context:' . $group('1n', 'inline_1', '1n_inline_1_child', '~') . '}',
            ]]),
            $save(['data' => [
                $t('1n') => ['{new:tx_styleguide_inline_1n}' => ['pid' => '2', 'inline_1' => '{new:tx_styleguide_inline_1n_inline_1_child}']],
                $t('1n_inline_1_child') => ['{new:tx_styleguide_inline_1n_inline_1_child}' => ['pid' => '2', 'input_1' => 'Child of a new record']],
            ], 'uc' => ['inlineView' => [$t('1n') => ['{new:tx_styleguide_inline_1n}' => [$t('1n_inline_1_child') => ['{new:tx_styleguide_inline_1n_inline_1_child}' => '1']]]]]]),
            $follow,
        ];
        $basic = 'tx_styleguide_elements_basic';
        $only = static fn(string $table, string $fields): string => '&columnsOnly%5B' . $table . '%5D=' . $fields;
        $elementSteps = [
            $form($basic, 1),
            $save(['data' => [$basic => ['1' => [
                'color_1' => '#123456', 'color_4' => '', 'color_5' => '#12345678', 'password_1' => 'changed', 'password_2' => 'changed too',
                'json_1' => '{"changed":true}', 'uuid_1' => 'invalid', 'uuid_2' => '3f2b1c9e-6f0a-4a57-9d60-0a4ff8a3f00f',
                'radio_5' => '4',
            ]]]]),
            $follow,
            $save(['data' => [$basic => ['1' => ['json_1' => '{invalid', 'color_1' => 'no color']]]]),
            $follow,
            $edit('edit%5B' . $basic . '%5D%5B2%5D=new', 2),
        ];
        $itemSteps = [
            $form('be_groups', 1),
            $form('be_users', 2, $only('be_users', 'username,lang,userMods,allowed_languages')),
            $form('sys_file_metadata', 1),
            // the own account and all page types of an administrator
            $form('be_users', 1, $only('be_users', 'disable')),
            $form('pages', 2, $only('pages', 'doktype')),
            $form('tx_rustoracle_permissions', 1),
            $form('tt_content', 3, $only('tt_content', 'category_field,selected_categories')),
        ];
        $flexTree = static fn(string $table, string $field, int $uid, string $sheet, string $flexField): array => $ajax('/record/tree/fetchData', $query([
            'uid' => $uid,
            'command' => 'edit',
            'tableName' => $table,
            'fieldName' => $field,
            'defaultValues' => '[]',
            'overrideValues' => '[]',
            'recordTypeValue' => '0',
            'dataStructureIdentifier' => '{"type":"tca","tableName":"' . $table . '","fieldName":"' . $field . '","dataStructureKey":"default"}',
            'flexFormSheetName' => $sheet,
            'flexFormFieldName' => $flexField,
            'flexFormContainerName' => '',
            'flexFormContainerIdentifier' => '',
            'flexFormContainerFieldName' => '',
            'flexFormSectionContainerIsNew' => '',
        ]));
        $flex = 'tx_styleguide_flex';
        $flexInline = 'data-2-tx_styleguide_flex-1-flex_3---data---sInline---lDEF---inline_1---vDEF-tx_styleguide_flex_flex_3_inline_1_child';
        $flexFile = 'data-2-tx_styleguide_flex-1-flex_6---data---sInline---lDEF---file_1---vDEF-sys_file_reference';
        $containerAdd = static fn(string $field, string $sheet, string $section, string $container): array => $ajax('/record/flex/containeradd', '', 'POST', [
            'vanillaUid' => '1',
            'databaseRowUid' => '1',
            'command' => 'edit',
            'tableName' => $flex,
            'fieldName' => $field,
            'recordTypeValue' => '0',
            'dataStructureIdentifier' => '{"type":"tca","tableName":"tx_styleguide_flex","fieldName":"' . $field . '","dataStructureKey":"default"}',
            'flexFormSheetName' => $sheet,
            'flexFormFieldName' => $section,
            'flexFormContainerName' => $container,
        ]);
        $flexSteps = [
            $form('tx_styleguide_elements_select', 1),
            $flexTree('tx_styleguide_elements_select', 'flex_1', 1, 'sTree', 'select_tree_1'),
            $flexTree('tx_styleguide_elements_select', 'flex_1', 1, 'sTree', 'missing'),
            $form($flex, 1),
            $inline('details', $flexInline, [$flexInline . '-1']),
            $inline('create', $flexInline, [$flexInline]),
            $reference('details', $flexFile, [$flexFile . '-4']),
            $save(['data' => [$flex => ['1' => [
                'flex_file_1' => ['data' => ['sDEF' => ['lDEF' => ['input_1' => ['vDEF' => 'Changed']]]]],
                'flex_2' => ['data' => ['sSection' => ['lDEF' => ['section_1' => ['el' => [
                    '5e8d1b2c3a4f1234567890' => ['_TOGGLE' => '1', 'container_1' => ['el' => ['input_1' => ['vDEF' => 'Changed in the section']]]],
                    '5e8d1b2c3a4f1234567892' => ['container_2' => ['el' => ['text_1' => ['vDEF' => 'Another container']]]],
                ]]]]]],
            ]]]]),
            $follow,
            $containerAdd('flex_2', 'sSection', 'section_1', 'container_1'),
            $containerAdd('flex_1', 'sSection', 'section', 'container'),
        ];

        yield 'one to many' => [array_merge($start('admin'), $oneToManySteps)];
        yield 'translated' => [array_merge($start('admin'), $translatedSteps)];
        yield 'relations' => [array_merge($start('admin'), $relationSteps)];
        yield 'others' => [array_merge($start('admin'), $otherSteps)];
        yield 'editor' => [array_merge($start('editor'), $oneToManySteps, $translatedSteps)];
        yield 'elements' => [array_merge($start('admin'), $elementSteps)];
        yield 'items' => [array_merge($start('admin'), $itemSteps)];
        yield 'flex' => [array_merge($start('admin'), $flexSteps)];
        // Fields of flex forms the group may edit, colors of the page TSconfig
        yield 'permissions' => [array_merge($start('editor'), [
            $form($flex, 1),
            $form($basic, 1),
            $form('be_users', 1),
        ])];

        $permissions = 'tx_rustoracle_permissions';
        $list = static fn(string $queryString): array => ['GET', $https . '/typo3/module/content/records?token={token:/typo3/module/content/records}&' . $queryString, ['headers' => ['Referer' => $https . '/typo3/main']]];
        $flexValues = static fn(string $sheet, array $values): array => ['data' => [$sheet => ['lDEF' => array_map(static fn(string $value): array => ['vDEF' => $value], $values)]]];
        $forgedSave = $save(['data' => [$permissions => ['1' => [
            'title' => 'Changed',
            'excluded' => 'Changed',
            'allowed' => 'Changed',
            'admin_only' => 'Changed',
            'auth' => 'b',
            'sys_language_uid' => '1',
            'flex' => array_replace_recursive(
                $flexValues('sDEF', ['allowed' => 'Changed', 'forbidden' => 'Changed', 'free' => 'Changed']),
                $flexValues('other', ['allowed' => 'Changed', 'free' => 'Changed']),
            ),
        ]]]]);
        $permissionFiles = 'data-2-' . $permissions . '-1-files-sys_file_reference';
        $permissionPages = 'data-2-' . $permissions . '-1-pages-pages';
        yield 'restrictions' => [array_merge($start('editor'), [
            $form($permissions, 1),
            $inline('details', $permissionPages, [$permissionPages . '-7']),
            $reference('details', $permissionFiles, [$permissionFiles . '-5']),
            $forgedSave,
            $follow,
            $form($permissions, 2),
            $form($permissions, 4),
            $form($permissions, 3),
            // the page may be edited, but not deleted, or its content only
            $form('pages', 2, '&module=site_configuration'),
            $form('pages', 7, '&module=records'),
            $save(['data' => ['pages' => ['7' => ['title' => 'Changed', 'doktype' => '3']]]]),
            $form('pages', 5),
            $list('id=2&CB%5Bel%5D%5Btt_content%7C1%5D=1&CB%5BsetCopyMode%5D=1'),
            $list('id=0'),
            $list('id=5'),
            $list('id=6'),
            $list('id=7'),
            $list('id=8'),
        ])];
        yield 'restricted group' => [array_merge($start('restricted'), [
            $form($permissions, 1),
            $forgedSave,
            $follow,
            $list('id=2&languages%5B0%5D=0&languages%5B1%5D=1'),
        ])];
        yield 'translator' => [array_merge($start('translator'), [
            $form($permissions, 5),
            $form($permissions, 1),
            $form('tt_content', 2),
            // the root level offers the languages of all sites
            $form($permissions, 14),
            $form($permissions, 5),
            $save(['data' => [$permissions => ['5' => ['title' => 'Geändert', 'sys_language_uid' => '0']]]]),
            $follow,
            $list('id=2'),
        ])];

        // The configuration of the parent field only comes from the signed context
        $signed = static function (string $path, string $objectGroup, string $record) use ($ajax): array {
            $request = static fn(string $action, ?string $context): array => $ajax($path . $action, '', 'POST', [
                'ajax' => array_filter([$objectGroup . $record, 'context' => $context], static fn(?string $value): bool => $value !== null),
            ]);
            $steps = [];
            foreach (['details', 'create', 'synchronizelocalize'] as $action) {
                array_push(
                    $steps,
                    $request($action, null),
                    $request($action, ''),
                    $request($action, '{"config":"","hmac":""}'),
                    $request($action, '{"config":"{\\"type\\":\\"inline\\"}"}'),
                    $request($action, '{wrongContext:' . $objectGroup . '}'),
                    $request($action, '{tamperedContext:' . $objectGroup . '}'),
                );
            }
            return $steps;
        };
        yield 'signatures' => [array_merge(
            $start('editor'),
            [$form($permissions, 1)],
            $signed('/record/inline/', $permissionPages, '-7'),
            $signed('/file/reference/', $permissionFiles, '-5'),
            // signed, but for the other controller
            [
                $inline('details', $permissionFiles, [$permissionPages . '-7']),
                $reference('details', $permissionPages, [$permissionFiles . '-5']),
            ],
        )];

        $process = static fn(array $body): array => $ajax('/record/process', '', 'POST', $body);
        $command = static fn(string $table, int $uid, string $command, string $value = '1'): array => $process(['cmd' => [$table => [$uid => [$command => $value]]]]);
        yield 'commands' => [array_merge($start('editor'), [
            // a table the group may not modify
            $command('tx_styleguide_inline_11', 1, 'delete'),
            $command('tx_styleguide_inline_11', 1, 'undelete'),
            // from a page that is not shown, and with a value the group may not use
            $command($permissions, 2, 'copy', '2'),
            $command($permissions, 2, 'localize'),
            $command($permissions, 6, 'copy', '2'),
            $command($permissions, 6, 'move', '2'),
            $command($permissions, 6, 'localize'),
            $command($permissions, 6, 'delete'),
            $command($permissions, 9, 'undelete'),
            // from and to a page whose content may not be edited
            $command($permissions, 7, 'move', '2'),
            $command($permissions, 7, 'move', '7'),
            $command($permissions, 1, 'move', '7'),
            $command($permissions, 7, 'delete'),
            $command($permissions, 8, 'undelete'),
            // pages that may not be deleted, created or edited, and locked ones
            $command('pages', 7, 'move', '2'),
            $command('pages', 11, 'move', '5'),
            $command('pages', 5, 'move', '-8'),
            $command('pages', 8, 'move', '2'),
            $command('pages', 7, 'delete'),
            $command('pages', 8, 'delete'),
            $command('pages', 2, 'delete'),
            // branches with pages that are not shown or locked
            $command('pages', 10, 'copy', '-10'),
            $command('pages', 10, 'delete'),
            $command('pages', 13, 'delete'),
            // children in a table the group may not modify
            $command($permissions, 1, 'delete'),
            $command($permissions, 11, 'undelete'),
            // a file outside the file mounts
            $process(['data' => ['sys_file_reference' => ['NEW1' => ['pid' => '2', 'uid_local' => '3', 'uid_foreign' => '3', 'tablenames' => $permissions, 'fieldname' => 'files']]]]),
            $process(['data' => ['sys_file_metadata' => ['3' => ['title' => 'Changed']]]]),
        ]), ['editor' => "setup.default.copyLevels = 2\nsetup.default.recursiveDelete = 1"]];
    }

    protected function setUp(): void
    {
        parent::setUp();
        $this->importCSVDataSet(__DIR__ . '/StyleguideFixtures/styleguide.csv');
        $this->writeSiteConfiguration(
            'files',
            $this->buildSiteConfiguration(1, '/'),
            [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
            ],
        );
        GeneralUtility::rmdir($this->instancePath . '/fileadmin', true);
        GeneralUtility::rmdir($this->instancePath . '/typo3temp/assets/_processed_', true);
        GeneralUtility::mkdir_deep($this->instancePath . '/fileadmin');
        foreach (self::FILES as $file => $content) {
            GeneralUtility::mkdir_deep(dirname($this->instancePath . '/' . $file));
            file_put_contents($this->instancePath . '/' . $file, self::content($content));
        }
        $paths = [];
        $iterator = new \RecursiveIteratorIterator(
            new \RecursiveDirectoryIterator($this->instancePath . '/fileadmin', \FilesystemIterator::SKIP_DOTS),
            \RecursiveIteratorIterator::CHILD_FIRST
        );
        foreach ($iterator as $path) {
            $paths[] = $path->getPathname();
        }
        $paths[] = $this->instancePath . '/fileadmin';
        foreach ($paths as $path) {
            touch($path, self::MTIME);
        }
        clearstatcache();
        // index the files in their order, the metadata of the first image has texts
        $storage = $this->get(StorageRepository::class)->findByUid(1);
        foreach (array_keys(self::FILES) as $file) {
            $storage->getFile(substr($file, strlen('fileadmin')));
        }
        $connectionPool = $this->get(ConnectionPool::class);
        $connectionPool->getConnectionForTable('sys_file_metadata')->update(
            'sys_file_metadata',
            ['title' => 'Title of the image', 'alternative' => 'Alternative of the image', 'description' => 'Description of the image'],
            ['file' => 1]
        );
        foreach (self::RECORDS as $table => $rows) {
            $columns = array_keys($connectionPool->getConnectionForTable($table)->getSchemaInformation()->getTableInfo($table)->getColumnInfos());
            foreach ($rows as $row) {
                if (in_array('pid', $columns, true)) {
                    $row += array_intersect_key(['pid' => 2, 'tstamp' => 1700000000, 'crdate' => 1700000000, 'sorting' => $row['uid'] * 256], array_flip($columns));
                }
                $connectionPool->getConnectionForTable($table)->insert($table, $row);
            }
        }
    }

    private static function content(string $content): string
    {
        if (str_starts_with($content, '@')) {
            return (string)file_get_contents(ORIGINAL_ROOT . substr($content, 1));
        }
        return $content;
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(array $steps, array $tsConfig = []): void
    {
        $this->scenarioStart = time();
        self::$languageDomainCacheBust = $this->get(PackageDependentCacheIdentifier::class)
            ->withAdditionalHashedIdentifier('JavaScriptLanguageDomain')->toString();
        $this->get(CacheManager::class)->getCache('ratelimiter')->flush();
        $hash = GeneralUtility::makeInstance(PasswordHashFactory::class)->getDefaultHashInstance('BE')->getHashedPassword(self::PASSWORD);
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('be_users');
        $connection->update('be_users', ['password' => $hash], ['deleted' => 0]);
        foreach ($tsConfig as $username => $typoScript) {
            $connection->update('be_users', ['TSconfig' => $typoScript], ['username' => $username]);
        }

        $database = $this->databaseContents();
        $files = $this->fileSystem();
        $jar = [];
        $recorded = [];
        $bodies = [];
        $locations = [];
        foreach ($steps as $index => $step) {
            [$method, $url] = $step;
            $options = $step[2] ?? [];
            $template = [
                'url' => $url,
                'body' => $options['body'] ?? null,
            ];
            $body = $this->resolvePlaceholders($options['body'] ?? null, $bodies, $locations);
            $url = $this->resolvePlaceholders($url, $bodies, $locations);
            $request = [
                'method' => $method,
                'url' => $url,
                'headers' => $options['headers'] ?? [],
                'server' => [],
                'cookies' => $jar,
                'body' => $body,
                'files' => $this->uploadedFiles($options['files'] ?? [], $index),
                'template' => $template,
                'compare' => $options['compare'] ?? true,
            ];
            $response = $this->executeRequest($request);
            $jar = $this->updateJar($jar, $response['headers']['Set-Cookie'] ?? []);
            $location = implode("\n", $response['headers']['location'] ?? []);
            $bodies[] = $response['body'] . "\n" . $location;
            if ($location !== '') {
                $locations[] = $location;
            }
            $recorded[] = [
                'request' => $request,
                'response' => $response,
                'database' => $this->observedTables(),
            ];
        }

        self::$scenarios[$this->dataName()] = [
            'tsConfig' => $tsConfig,
            'database' => $database,
            'files' => $files,
            'steps' => $recorded,
        ];
        self::$environment = $this->environment();
        self::assertTrue(true);
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $json = json_encode(
            ['environment' => self::$environment, 'scenarios' => self::$scenarios],
            JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PARTIAL_OUTPUT_ON_ERROR
        );
        $root = rtrim(ORIGINAL_ROOT, '/');
        $json = str_replace([Environment::getProjectPath(), $root], ['/instance', '/repository'], $json);
        file_put_contents(__DIR__ . '/../tests/fixtures/form-engine-styleguide.json', $json . "\n");
    }

    /**
     * Writes the uploaded files of a step to temporary files with the modification time of the
     * scenario's files; the request moves them into the storage.
     */
    private function uploadedFiles(array $files, int $index): array
    {
        $uploaded = [];
        foreach ($files as $field => $file) {
            $content = self::content($file['content']);
            $path = Environment::getVarPath() . '/transient/upload-' . $index . '-' . $field;
            GeneralUtility::mkdir_deep(dirname($path));
            file_put_contents($path, $content);
            touch($path, self::MTIME);
            clearstatcache();
            $uploaded[$field] = [
                'path' => $path,
                'name' => $file['name'],
                'type' => $file['type'],
                'size' => strlen($content),
                'content' => base64_encode($content),
            ];
        }
        return $uploaded;
    }

    /**
     * Resolves the placeholders of a request template, in values and keys.
     */
    private function resolvePlaceholders(mixed $value, array $bodies, array $locations): mixed
    {
        if (is_array($value)) {
            $resolved = [];
            foreach ($value as $key => $item) {
                $key = is_string($key) ? $this->resolvePlaceholders($key, $bodies, $locations) : $key;
                $resolved[$key] = $this->resolvePlaceholders($item, $bodies, $locations);
            }
            return $resolved;
        }
        if (!is_string($value)) {
            return $value;
        }
        $value = str_replace('{languageDomainCacheBust}', self::$languageDomainCacheBust, $value);
        return preg_replace_callback('/\\{(requestToken|token:[^}]+|location|formAction|popViewId|new:[a-z0-9_]+|(?:wrongC|tamperedC|c)ontext:[^}]+|imageManipulation:[a-z]+|imageProcess)\\}/', static function (array $placeholder) use ($bodies, $locations): string {
            $name = $placeholder[1];
            if ($name === 'location') {
                return (string)end($locations);
            }
            $transform = static fn(string $value): string => $value;
            if ($name === 'requestToken') {
                $pattern = '/(?:name="__RequestToken" value="|"requestToken":")([^"]*)"/';
            } elseif ($name === 'formAction') {
                // the edit form, not the search form of an element browser opened since
                $pattern = '/<form\s+action="([^"]*\/record\/edit[^"]*)"\s+method="post"/';
                $transform = static fn(string $value): string => htmlspecialchars_decode($value);
            } elseif ($name === 'popViewId') {
                $pattern = '/name="popViewId" value="([^"]*)"/';
            } elseif (str_starts_with($name, 'new:')) {
                $pattern = '/data\[' . preg_quote(substr($name, 4), '/') . '\]\[(NEW[0-9a-zA-Z]+)\]/';
            } elseif (str_contains($name, 'ontext:')) {
                // `JSON.stringify()` of the context in `TYPO3.settings.FormEngineInline`
                $pattern = '/"' . str_replace('~', 'NEW[0-9a-zA-Z]+', preg_quote(explode(':', $name, 2)[1], '/')) . '":\{(?:"min"|"top"):.*?"context":(\{"config":"(?:[^"\\\\]|\\\\.)*","hmac":"[0-9a-f]+"\})/';
                $transform = static function (string $value) use ($name): string {
                    $context = json_decode($value, true);
                    if (str_starts_with($name, 'wrong')) {
                        $context['hmac'] = str_repeat('0', 40);
                    } elseif (str_starts_with($name, 'tampered')) {
                        $context['config'] = '{"tampered":true,' . substr($context['config'], 1);
                    }
                    return (string)json_encode($context, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
                };
            } elseif (str_starts_with($name, 'imageManipulation:')) {
                $pattern = '/data-payload="([^"]*)"/';
                $key = substr($name, 18);
                $transform = static fn(string $value): string => (string)(json_decode(htmlspecialchars_decode($value), true)[$key] ?? '');
            } elseif ($name === 'imageProcess') {
                $pattern = '#(\\\\?/typo3\\\\?/image\\\\?/process\?token=[0-9a-f]+&(?:amp;)?id=[0-9]+)#';
                $transform = static fn(string $value): string => str_replace(['\\/', '&amp;'], ['/', '&'], $value);
            } else {
                $pattern = '#' . str_replace('/', '\\\\?/', preg_quote(substr($name, 6), '#')) . '\\?token=([0-9a-f]+)#';
            }
            foreach (array_reverse($bodies) as $body) {
                // the HTML of FormEngine's AJAX responses is the `data` of their JSON
                $json = json_decode(explode("\n", $body)[0], true);
                $texts = is_array($json) && is_string($json['data'] ?? null) ? [$body, $json['data']] : [$body];
                foreach ($texts as $text) {
                    if (preg_match($pattern, $text, $matches)) {
                        return $transform($matches[1]);
                    }
                }
            }
            return '';
        }, $value);
    }

    /**
     * Runs one request through the entry point of `index.php` with a fresh container.
     */
    private function executeRequest(array $request): array
    {
        $uri = new \TYPO3\CMS\Core\Http\Uri($request['url']);
        $query = [];
        parse_str($uri->getQuery(), $query);
        $server = self::serverParams($request);
        FrameworkState::push();
        FrameworkState::reset();
        unset($GLOBALS['LANG'], $GLOBALS['BE_USER']);
        $GLOBALS['_SERVER'] = $server + $GLOBALS['_SERVER'];
        try {
            $container = Bootstrap::init(ClassLoadingInformation::getClassLoader());
            $time = time();
            $GLOBALS['EXEC_TIME'] = $time;
            $GLOBALS['SIM_EXEC_TIME'] = $time;
            $GLOBALS['ACCESS_TIME'] = $time - $time % 60;
            $GLOBALS['SIM_ACCESS_TIME'] = $GLOBALS['ACCESS_TIME'];
            $requestId = $container->get(RequestId::class);
            $globals = [
                'execTime' => $time,
                'requestId' => [
                    'long' => $requestId->long,
                    'short' => $requestId->short,
                    'microtime' => $requestId->microtime,
                    'nonce' => $requestId->nonce->value,
                ],
            ];
            $serverRequest = (new ServerRequest($uri, $request['method'], 'php://input', $request['headers'], $server))
                ->withCookieParams($request['cookies'])
                ->withQueryParams($query)
                ->withAttribute('typo3.testing.context', new InternalRequestContext());
            if ($request['body'] !== null) {
                $serverRequest = $serverRequest->withParsedBody($request['body']);
            }
            if ($request['files'] !== []) {
                $uploadedFiles = [];
                foreach ($request['files'] as $field => $file) {
                    $uploadedFiles[$field] = new UploadedFile($file['path'], $file['size'], UPLOAD_ERR_OK, $file['name'], $file['type']);
                }
                $serverRequest = $serverRequest->withUploadedFiles($uploadedFiles);
            }
            try {
                $response = $container->get(Application::class)->handle($serverRequest);
            } catch (StatusException $exception) {
                $response = $this->productionExceptionHandlerOutput($exception);
            } catch (\Throwable $exception) {
                $response = [
                    'status' => 500,
                    'headers' => [],
                    'body' => '',
                    'exception' => ['class' => get_class($exception), 'code' => $exception->getCode(), 'message' => $exception->getMessage()],
                ];
            }
            $globals['timeAfter'] = time();
        } finally {
            while (ob_get_level() > 1) {
                ob_end_clean();
            }
            FrameworkState::pop();
        }
        clearstatcache();
        if (is_array($response)) {
            return $response + ['globals' => $globals];
        }
        return [
            'status' => $response->getStatusCode(),
            'headers' => $response->getHeaders(),
            'body' => (string)$response->getBody(),
            'globals' => $globals,
        ];
    }

    /**
     * The server parameters a web server sets for the request (`$_SERVER`).
     */
    private static function serverParams(array $request): array
    {
        $uri = new \TYPO3\CMS\Core\Http\Uri($request['url']);
        $https = $uri->getScheme() === 'https';
        $host = $uri->getHost() . ($uri->getPort() !== null ? ':' . $uri->getPort() : '');
        $server = [
            'DOCUMENT_ROOT' => Environment::getPublicPath(),
            'HTTP_HOST' => $host,
            'SERVER_NAME' => $uri->getHost(),
            'SERVER_PORT' => (string)($uri->getPort() ?? ($https ? 443 : 80)),
            'SERVER_ADDR' => '127.0.0.1',
            'REMOTE_ADDR' => '127.0.0.1',
            'SCRIPT_NAME' => '/index.php',
            'SCRIPT_FILENAME' => Environment::getPublicPath() . '/index.php',
            'PHP_SELF' => '/index.php',
            'QUERY_STRING' => $uri->getQuery(),
            'REQUEST_URI' => $uri->getPath() . ($uri->getQuery() !== '' ? '?' . $uri->getQuery() : ''),
            'REQUEST_METHOD' => $request['method'],
            'HTTPS' => $https ? 'on' : 'off',
        ];
        foreach ($request['headers'] as $name => $value) {
            $server['HTTP_' . strtoupper(str_replace('-', '_', $name))] = $value;
        }
        return $request['server'] + $server;
    }

    private function productionExceptionHandlerOutput(StatusException $exception): array
    {
        $status = 500;
        foreach ($exception->getStatusHeaders() as $header) {
            if (preg_match('/^HTTP\/[\d.]+\s+(\d{3})/', $header, $matches)) {
                $status = (int)$matches[1];
                break;
            }
        }
        return [
            'status' => $status,
            'headers' => ['Content-Type' => ['text/html; charset=UTF-8']],
            'body' => GeneralUtility::makeInstance(ErrorPageController::class)->errorAction(
                $exception->getTitle(),
                $exception->getMessage(),
                $exception->getCode(),
                $status
            ),
            'exception' => ['class' => get_class($exception), 'code' => $exception->getCode()],
        ];
    }

    private function updateJar(array $jar, array $setCookies): array
    {
        foreach ($setCookies as $setCookie) {
            $parts = explode(';', $setCookie);
            [$name, $value] = explode('=', array_shift($parts), 2) + [1 => ''];
            $expired = $value === 'deleted';
            foreach ($parts as $part) {
                if (strcasecmp(trim($part), 'Max-Age=0') === 0) {
                    $expired = true;
                }
            }
            if ($expired) {
                unset($jar[$name]);
            } else {
                $jar[$name] = urldecode($value);
            }
        }
        return $jar;
    }

    /**
     * The observed tables; the file times FAL stores (`creation_date` is the inode change time,
     * `modification_date` of files written by a request the time of the request) are replaced
     * by markers.
     */
    private function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = [];
        $observed = self::OBSERVED_TABLES;
        foreach (array_keys(self::RECORDS) as $table) {
            $observed[$table] ??= ['*', str_ends_with($table, '_rel') ? 'uid_local, uid_foreign, sorting' : 'uid'];
        }
        foreach ($observed as $table => [$columns, $order]) {
            $rows = $connection
                ->executeQuery('SELECT ' . $columns . ' FROM ' . $table . ' ORDER BY ' . $order)
                ->fetchAllAssociative();
            if ($table === 'sys_file') {
                foreach ($rows as &$row) {
                    $row['creation_date'] = (int)$row['creation_date'] > 0 ? '@ctime' : $row['creation_date'];
                    $row['modification_date'] = (int)$row['modification_date'] >= $this->scenarioStart - 60 ? '@mtime' : $row['modification_date'];
                }
                unset($row);
            }
            if (($this->observed[$table] ?? null) !== $rows) {
                $tables[$table] = $rows;
                $this->observed[$table] = $rows;
            }
        }
        return $tables;
    }

    /**
     * The files and folders of `fileadmin/` and of the processing folder of the fallback storage:
     * type, size and SHA1 of the files, the modification time of both.
     */
    private function fileSystem(): array
    {
        clearstatcache();
        $entries = [];
        foreach (['fileadmin', 'typo3temp/assets/_processed_'] as $root) {
            $directory = $this->instancePath . '/' . $root;
            if (!is_dir($directory)) {
                continue;
            }
            $entries[$root] = ['type' => 'dir', 'mtime' => filemtime($directory)];
            $iterator = new \RecursiveIteratorIterator(
                new \RecursiveDirectoryIterator($directory, \FilesystemIterator::SKIP_DOTS),
                \RecursiveIteratorIterator::SELF_FIRST
            );
            foreach ($iterator as $path) {
                $relative = $root . '/' . substr($path->getPathname(), strlen($directory) + 1);
                if ($path->isDir()) {
                    $entries[$relative] = ['type' => 'dir', 'mtime' => $path->getMTime()];
                } else {
                    $content = (string)file_get_contents($path->getPathname());
                    $entries[$relative] = [
                        'type' => 'file',
                        'mtime' => $path->getMTime(),
                        'size' => strlen($content),
                        'sha1' => sha1($content),
                    ];
                    if (strlen($content) <= 65536) {
                        $entries[$relative]['content'] = base64_encode($content);
                    }
                }
            }
        }
        ksort($entries, SORT_STRING);
        return $entries;
    }

    private function databaseContents(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $contents = [];
        foreach ($connection->createSchemaManager()->listTableNames() as $table) {
            if (str_starts_with($table, 'cache_')) {
                continue;
            }
            $queryBuilder = $connection->createQueryBuilder();
            $queryBuilder->getRestrictions()->removeAll();
            $rows = $queryBuilder->select('*')->from($table)->executeQuery()->fetchAllAssociative();
            if ($rows !== []) {
                $contents[$table] = $rows;
            }
        }
        return $contents;
    }

    /**
     * The merged `Configuration/Backend/Modules.php` of the active packages, as the
     * `backend.modules` service collects them.
     */
    public static function moduleConfigurations(PackageManager $packageManager): array
    {
        $modules = [];
        foreach ($packageManager->getActivePackages() as $package) {
            $file = $package->getPackagePath() . 'Configuration/Backend/Modules.php';
            if (!is_file($file)) {
                continue;
            }
            $definitions = require $file;
            if (!is_array($definitions)) {
                continue;
            }
            foreach ($definitions as &$definition) {
                $definition['packageName'] = $package->getValueFromComposerManifest('name');
                $definition['absolutePackagePath'] = $package->getPackagePath();
            }
            unset($definition);
            $modules = array_merge($modules, $definitions);
        }
        return json_decode(json_encode($modules, JSON_PARTIAL_OUTPUT_ON_ERROR), true);
    }

    /**
     * What the system information toolbar item reads of PHP and the database.
     */
    public static function systemInformation(): array
    {
        $debuggers = [];
        foreach (['xdebug', 'Zend Debugger'] as $debugger) {
            if (extension_loaded($debugger)) {
                $debuggers[] = sprintf('%s %s', $debugger, phpversion($debugger) ?: '');
            }
        }
        $databases = [];
        $connectionPool = GeneralUtility::makeInstance(ConnectionPool::class);
        foreach ($connectionPool->getConnectionNames() as $connectionName) {
            $databases[$connectionName] = $connectionPool->getConnectionByName($connectionName)->getPlatformServerVersion();
        }
        return [
            'phpVersion' => PHP_VERSION,
            'operatingSystem' => PHP_OS . ' ' . php_uname('r'),
            'operatingSystemFamily' => PHP_OS_FAMILY,
            'webServer' => $_SERVER['SERVER_SOFTWARE'] ?? '',
            'debuggers' => $debuggers,
            'databases' => $databases,
            'composerMode' => Environment::isComposerMode(),
            'timezone' => date_default_timezone_get(),
        ];
    }

    private function environment(): array
    {
        $packages = [];
        foreach ($this->get(PackageManager::class)->getActivePackages() as $package) {
            $javaScriptModules = $package->getPackagePath() . 'Configuration/JavaScriptModules.php';
            $packages[] = [
                'key' => $package->getPackageKey(),
                'composerName' => $package->getValueFromComposerManifest('name'),
                'version' => $package->getPackageMetaData()->getVersion(),
                'path' => $package->getPackagePath(),
                'realPath' => realpath($package->getPackagePath()) . '/',
                'javaScriptModules' => is_file($javaScriptModules) ? require $javaScriptModules : null,
            ];
        }
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $schema = $connection
            ->executeQuery("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'cache_%' AND name NOT LIKE 'sqlite_%'")
            ->fetchFirstColumn();
        $routes = [];
        foreach ($this->get(Router::class)->getRoutes() as $identifier => $route) {
            $options = $route->getOptions();
            unset($options['compiler_class'], $options['utf8'], $options['absolutePackagePath']);
            if (($options['module'] ?? null) instanceof ModuleInterface) {
                $options['module'] = $options['module']->getIdentifier();
            }
            $routes[$identifier] = [
                'path' => $route->getPath(),
                'methods' => $route->getMethods(),
                'options' => json_decode(json_encode($options, JSON_PARTIAL_OUTPUT_ON_ERROR), true),
            ];
        }
        $resolver = $this->get(MiddlewareStackResolver::class);
        $importMap = $this->get(ImportMapFactory::class)->create();
        $importMaps = (new \ReflectionMethod($importMap, 'getImportMaps'))->invoke($importMap);
        $cacheIdentifier = $this->get(PackageDependentCacheIdentifier::class);
        return [
            'projectPath' => Environment::getProjectPath(),
            'publicPath' => Environment::getPublicPath(),
            'labelsPath' => Environment::getLabelsPath(),
            'context' => (string)Environment::getContext(),
            'packages' => $packages,
            'schema' => $schema,
            'middlewares' => [
                'core' => array_keys($resolver->resolve('core')->getArrayCopy()),
                'backend' => array_keys($resolver->resolve('backend')->getArrayCopy()),
                'frontend' => array_keys($resolver->resolve('frontend')->getArrayCopy()),
            ],
            'routes' => $routes,
            'modules' => self::moduleConfigurations($this->get(PackageManager::class)),
            'systemInformation' => self::systemInformation(),
            'sites' => ['files' => file_get_contents($this->instancePath . '/typo3conf/sites/files/config.yaml')],
            'mtime' => self::MTIME,
            'backendIconsCacheIdentifier' => $this->get(IconRegistry::class)->getBackendIconsCacheIdentifier(),
            'javaScriptLanguageDomainCacheIdentifier' => $cacheIdentifier->withAdditionalHashedIdentifier('JavaScriptLanguageDomain')->toString(),
            'importMaps' => $importMaps,
            'tca' => $GLOBALS['TCA'],
            'confVars' => [
                'FE' => $GLOBALS['TYPO3_CONF_VARS']['FE'],
                'BE' => $GLOBALS['TYPO3_CONF_VARS']['BE'],
                'SYS' => $GLOBALS['TYPO3_CONF_VARS']['SYS'],
                'GFX' => $GLOBALS['TYPO3_CONF_VARS']['GFX'],
                'EXTENSIONS' => $GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS'] ?? [],
                'EXTCONF' => ['backend' => $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['backend'] ?? []],
                'LANG' => $GLOBALS['TYPO3_CONF_VARS']['LANG'] ?? [],
                'RTE' => $GLOBALS['TYPO3_CONF_VARS']['RTE'] ?? [],
            ],
            'codeEditor' => json_decode(json_encode((new \ReflectionMethod(CodeEditor::class, 'buildConfiguration'))->invoke(GeneralUtility::makeInstance(CodeEditor::class))), true),
            'maxUploadFileSize' => GeneralUtility::getMaxUploadFileSize(),
        ];
    }
}
