<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Form;

use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\TestingFramework\Core\Testbase;

require_once __DIR__ . '/FormContentElementOracleTest.php';

/**
 * Records the list of forms and what it creates, duplicates and deletes in all storages, for users with different
 * rights and with hostile values; with the files, the records, the reference index and the cached pages afterwards.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/form/oracle/FormManagerOracleTest.php
 */
class FormManagerOracleTest extends FormContentElementOracleTest
{
    protected const FIXTURE = '../../../form/tests/fixtures/form-manager.json';

    /** Symbolic links below `fileadmin/` that leave the folder of the forms. */
    protected const LINKS = [
        'fileadmin/form_definitions/linked' => '../secret',
        'fileadmin/form_definitions/link.form.yaml' => '../secret/hidden.form.yaml',
    ];

    protected const MANAGER = '/typo3/module/form/overview';

    protected const FORMS = '1:/form_definitions/';

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust forms',
            'caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]],
        ],
        'GFX' => ['processor_enabled' => false],
    ];

    protected function provideInstance(): void
    {
        parent::provideInstance();
        foreach (self::LINKS as $path => $target) {
            symlink($target, $this->instancePath . '/' . $path);
        }
        $this->touchFiles();
        $pool = $this->get(ConnectionPool::class);
        // Pages the visitors have in the cache: the first two refer to forms, the third does not
        foreach ([1 => 'Home', 21 => 'Contact', 22 => 'Imprint'] as $uid => $title) {
            if ($uid > 1) {
                $pool->getConnectionForTable('pages')->insert('pages', [
                    'uid' => $uid, 'pid' => 1, 'title' => $title, 'slug' => '/' . strtolower($title), 'doktype' => 1, 'perms_everybody' => 27, 'sorting' => $uid,
                ]);
            }
        }
        // A form on a page only administrators see
        $pool->getConnectionForTable('pages')->insert('pages', ['uid' => 30, 'pid' => 0, 'title' => 'Internal', 'slug' => '/', 'doktype' => 1, 'sorting' => 30]);
        $pool->getConnectionForTable('form_definition')->insert('form_definition', [
            'uid' => 6, 'pid' => 30, 'label' => 'Internal', 'identifier' => 'internal', 'tstamp' => 1700000000, 'crdate' => 1700000000,
            'configuration' => ['type' => 'Form', 'identifier' => 'internal', 'label' => 'Internal', 'prototypeName' => 'standard'],
        ]);
        $pool->getConnectionForTable('sys_template')->insert('sys_template', [
            'uid' => 1, 'pid' => 1, 'title' => 'Site', 'root' => 1, 'clear' => 3,
            'config' => "page = PAGE\npage.10 = TEXT\npage.10.value = Page",
        ]);
        $content = $pool->getConnectionForTable('tt_content');
        $content->delete('tt_content', ['CType' => 'form_formframework']);
        foreach ([
            201 => [1, self::CONTACT],
            202 => [21, self::CONTACT],
            203 => [21, '1'],
            204 => [21, self::SURVEY],
        ] as $uid => [$pid, $form]) {
            $content->insert('tt_content', [
                'uid' => $uid, 'pid' => $pid, 'sorting' => $uid, 'CType' => 'form_formframework', 'header' => 'Form <' . $uid . '>',
                'pi_flexform' => self::flexForm($form, ''), 'tstamp' => 1700000000, 'crdate' => 1700000000,
            ]);
        }
        // PostgreSQL counts rows with a given uid only then, and the replay continues behind them
        foreach (['pages', 'form_definition', 'tt_content'] as $table) {
            Testbase::resetTableSequences($pool->getConnectionForTable($table), $table);
        }
        $references = $pool->getConnectionForTable('sys_refindex');
        $contact = (int)$pool->getConnectionForTable('sys_file')->select(['uid'], 'sys_file', ['identifier' => '/form_definitions/contact.form.yaml'])->fetchOne();
        if ($contact === 0) {
            $contact = $this->get(\TYPO3\CMS\Core\Resource\StorageRepository::class)->findByUid(1)->getFile('/form_definitions/contact.form.yaml')->getUid();
        }
        foreach ([
            201 => ['sys_file', $contact, ''],
            202 => ['sys_file', $contact, ''],
            203 => ['form_definition', 1, ''],
            204 => ['_STRING', 0, self::SURVEY],
        ] as $uid => [$table, $target, $string]) {
            $references->insert('sys_refindex', [
                'hash' => md5('reference ' . $uid), 'tablename' => 'tt_content', 'recuid' => $uid, 'field' => 'pi_flexform',
                'flexpointer' => 'sDEF/lDEF/settings.persistenceIdentifier/vDEF', 'softref_key' => 'formPersistenceIdentifier', 'softref_id' => (string)$uid,
                'ref_table' => $table, 'ref_uid' => $target, 'ref_string' => $string,
            ]);
        }
    }

    protected function environment(): array
    {
        return parent::environment() + ['links' => self::LINKS];
    }

    protected function observedTables(): array
    {
        $tags = $this->get(ConnectionPool::class)->getConnectionForTable('cache_pages_tags')->executeQuery('SELECT DISTINCT tag FROM cache_pages_tags')->fetchFirstColumn();
        $rows = array_values(array_filter($tags, static fn(string $tag): bool => str_starts_with($tag, 'pageId_')));
        sort($rows);
        return parent::observedTables() + ['cachedPages' => $rows];
    }

    /**
     * Visits the pages, so that they are cached, and opens the list. The visits and the login are only preparation and
     * not compared; every answer of the manager is.
     */
    protected static function open(string $username): array
    {
        $https = 'https://localhost';
        return [
            ...self::start($username),
            ...array_map(static fn(string $path): array => ['GET', $https . $path, ['compare' => false]], ['/', '/contact', '/imprint']),
            ['GET', $https . '/typo3/module/form?token={token:/typo3/module/form}', ['headers' => ['Referer' => $https . '/typo3/main']]],
        ];
    }

    protected static function manager(string $query = '', ?array $body = null): array
    {
        $https = 'https://localhost';
        return [
            $body === null ? 'GET' : 'POST',
            $https . self::MANAGER . '?token={token:' . self::MANAGER . '}' . ($query !== '' ? '&' . $query : ''),
            ['headers' => ['Referer' => $https . '/typo3/main']] + ($body !== null ? ['body' => $body] : []),
        ];
    }

    /** The user moves to the group without the modules of the forms after the login, so that the tokens stay valid. */
    protected static function withoutModule(array $step): array
    {
        $step[2]['sql'] = ["UPDATE be_users SET usergroup = '13' WHERE uid = 10"];
        return $step;
    }

    public static function scenarios(): \Generator
    {
        $manager = self::manager(...);
        $action = static fn(string $action, array $body): array => $manager('controller=FormManager&action=' . $action, $body);
        $blank = 'EXT:form/Resources/Private/Backend/Templates/FormEditor/Yaml/NewForms/BlankForm.yaml';
        $contact = 'EXT:form/Resources/Private/Backend/Templates/FormEditor/Yaml/NewForms/SimpleContactForm.yaml';
        $create = static fn(string $name, string $storage, string $location, string $template = '', string $prototype = 'standard'): array => $action('create', [
            'formName' => $name, 'templatePath' => $template, 'prototypeName' => $prototype, 'storage' => $storage, 'storageLocation' => $location,
        ]);
        $duplicate = static fn(string $form, string $name, string $storage, string $location): array => $action('duplicate', [
            'formName' => $name, 'formPersistenceIdentifier' => $form, 'storage' => $storage, 'storageLocation' => $location,
        ]);
        $delete = static fn(string $form): array => $action('delete', ['formPersistenceIdentifier' => $form]);
        $references = static fn(string $form): array => $manager('controller=FormManager&action=references&formPersistenceIdentifier=' . rawurlencode($form));
        $fileForm = static fn(string $name): string => self::FORMS . $name . '.form.yaml';

        $list = [
            $manager(),
            $manager('searchTerm=CONTACT'),
            $manager('searchTerm=%20team%20'),
            $manager('searchTerm=nothing%3Cb%3E'),
            $manager('searchTerm=%25'),
            ...array_map(
                static fn(string $order): array => $manager('orderField=' . $order . '&orderDirection=desc'),
                ['name', 'storageLocation', 'referenceCount', 'identifier', 'unknown']
            ),
            $manager('orderField=referenceCount&orderDirection=asc'),
            $manager('orderField=name&orderDirection=sideways'),
            $manager('page=2'),
            $manager('page=0'),
            $manager('page=x'),
            $references(self::CONTACT),
            $references('1'),
            $references('2'),
            $references('6'),
            $references(self::SURVEY),
            $references($fileForm('missing')),
            $references('1:/secret/hidden.form.yaml'),
            $references('999'),
            $references(''),
        ];
        $creations = [
            $create('New form', 'database', '0'),
            $create('New form', 'database', '0', $contact),
            $create('New form', 'filemount', self::FORMS),
            $create('New form', 'filemount', self::FORMS, $contact),
            $create('Übergröße & <b>Bold</b> 日本', 'filemount', self::FORMS, $blank),
            $create('日本語', 'filemount', self::FORMS),
            $create('Under a file', 'filemount', '1:/form_definitions'),
            ...array_map(static fn(string $name): array => $create($name, 'filemount', self::FORMS), [
                '', '0', ' ', '../../secret/evil', '%2e%2e%2fevil', "nul\0byte", 'x.php', '.htaccess', '-', 'CON', str_repeat('long', 80),
                "a: b\nfinishers: []\n- c", "tab\tand \"quotes\" and 'apostrophes' \\ %", '# comment', '!php/object:O:8:"stdClass":0:{}', '&anchor *alias', '{{ x }}', '~', 'true', '1e3', '2020-01-01', ' spaces ', '@at `tick`',
            ]),
            ...array_map(static fn(string $name): array => $create($name, 'database', '0'), ['<script>alert(1)</script>', "a\nb", "'; DROP TABLE form_definition; --", '1']),
            ...array_map(static fn(string $location): array => $create('Location', 'filemount', $location), [
                '1:/form_definitions/team/', '1:/secret/', '1:/form_definitions/../secret/', '1:/form_definitions/%2e%2e/secret/', '1:/form_definitions/./', '1:/form_definitions//',
                "1:/form_definitions/\0", '1:/form_definitions/linked/', '1:/', '1:', '01:/form_definitions/', '2:/form_definitions/', ':/form_definitions/', '/form_definitions/', '../', '',
                'EXT:form_oracle/Resources/Private/Forms/', 'EXT:form_oracle/Resources/Private/Forms/../', 'EXT:form/',
            ]),
            ...array_map(static fn(string $location): array => $create('Location', 'database', $location), ['1', '-1', '00', '0 ', '0.0', '', 'x', self::FORMS]),
            $create('Mixed', 'filemount', '0'),
            $create('Mixed', 'extension', self::FORMS),
            $create('Mixed', 'extension', 'EXT:form_oracle/Resources/Private/Forms/'),
            $create('Mixed', 'unknown', self::FORMS),
            ...array_map(static fn(string $template): array => $create('Template', 'database', '0', $template), [
                self::SURVEY, '/etc/passwd', $blank . "\0", 'EXT:form/Resources/Private/Backend/Templates/FormEditor/Yaml/NewForms/../NewForms/BlankForm.yaml', '1:/form_definitions/contact.form.yaml', 'https://example.com/x.yaml', '0',
            ]),
            $create('Prototype', 'database', '0', $blank, 'missing'),
            $create('Prototype', 'database', '0', '', 'missing'),
            $action('create', ['formName' => 'Incomplete']),
            $manager('controller=FormManager&action=create&formName=Get&templatePath=&prototypeName=standard&storage=database&storageLocation=0'),
            $manager(),
        ];
        $copies = [
            $duplicate(self::CONTACT, 'Copy of the file', 'filemount', self::FORMS),
            $duplicate(self::CONTACT, 'Copy of the file', 'filemount', self::FORMS),
            $duplicate(self::CONTACT, 'File in the database', 'database', '0'),
            $duplicate('1', 'Record in a file', 'filemount', self::FORMS),
            $duplicate('1', 'Copy of the record', 'database', '0'),
            $duplicate(self::SURVEY, 'Copy of the extension', 'filemount', self::FORMS),
            $duplicate(self::SURVEY, 'Copy of the extension', 'database', '0'),
            $duplicate(self::SURVEY, 'Copy of the extension', 'extension', 'EXT:form_oracle/Resources/Private/Forms/'),
            ...array_map(static fn(string $form): array => $duplicate($form, 'Hostile', 'database', '0'), [
                '1:/secret/hidden.form.yaml', '1:/form_definitions/../secret/hidden.form.yaml', $fileForm('missing'), $fileForm('broken'), $fileForm('noform'), $fileForm('link'), $fileForm('linked/hidden'),
                '1:/form_definitions/other.yaml', '3', '4', '6', '999', 'NEW1', '-1', '', '1 ', 'EXT:form/Resources/Private/Backend/Templates/FormEditor/Yaml/NewForms/BlankForm.yaml', '/etc/passwd', "1:/form_definitions/contact.form.yaml\0",
            ]),
            $duplicate('1', '', 'database', '0'),
            $duplicate('1', 'Location', 'filemount', '1:/secret/'),
            $manager('controller=FormManager&action=duplicate&formName=Get&formPersistenceIdentifier=1&storage=database&storageLocation=0'),
            $manager(),
        ];
        $deletions = [
            ...array_map($delete, [
                self::CONTACT, '1', self::SURVEY, $fileForm('twice'), $fileForm('twice'), '2', '2', '6', $fileForm('team/team'), $fileForm('broken'), '3', '4', '999', 'NEW1', '', '1:/secret/hidden.form.yaml',
                '1:/form_definitions/../secret/hidden.form.yaml', '1:/form_definitions/%2e%2e/secret/hidden.form.yaml', '1:/form_definitions/other.yaml', $fileForm('linked/hidden'), $fileForm('link'), $fileForm('missing'),
                'EXT:form_oracle/Resources/Private/Forms/broken.form.yaml', self::FORMS, "1:/form_definitions/plain.form.yaml\0",
            ]),
            $manager('controller=FormManager&action=delete&formPersistenceIdentifier=' . rawurlencode($fileForm('plain'))),
            $manager(),
        ];
        yield 'forms revoked' => [[
            ...self::open('forms'),
            $create('Allowed', 'filemount', self::FORMS),
            self::withoutModule($manager()),
            $create('Refused', 'filemount', self::FORMS),
            $create('Refused', 'database', '0'),
            $duplicate($fileForm('plain'), 'Refused', 'filemount', self::FORMS),
            $delete($fileForm('plain')),
            $delete('2'),
            $references(self::CONTACT),
            $manager('searchTerm=contact'),
        ]];
        // Without records there are no duplicates, and forms of the same rank have the order of the file system
        $duplicates = $manager('orderField=duplicateIdentifier&orderDirection=desc');
        foreach (['admin', 'forms', 'reader', 'nomount', 'team', 'nomodule'] as $user) {
            foreach (['list' => $list, 'creations' => $creations, 'copies' => $copies, 'deletions' => $deletions] as $name => $steps) {
                yield $user . ' ' . $name => [[...self::open($user), ...$steps]];
            }
            if (in_array($user, ['admin', 'forms', 'reader'], true)) {
                yield $user . ' duplicates' => [[...self::open($user), $duplicates]];
            }
        }
    }
}
