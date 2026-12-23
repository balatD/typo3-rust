<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Server;

use PHPUnit\Framework\Attributes\Test;
use Symfony\Component\Filesystem\Filesystem;
use TYPO3\CMS\Core\Crypto\PasswordHashing\PasswordHashFactory;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\DataHandling\DataHandler;
use TYPO3\CMS\Core\Localization\LanguageServiceFactory;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Impexp\Utility\ImportExportUtility;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

require_once __DIR__ . '/InstanceSnapshotTrait.php';

/**
 * Sets up an instance with the theme Camino and the content of its distribution and writes it as
 * snapshot to `var/camino-instance/` for the Rust server.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/server/demo/CaminoInstanceTest.php
 *
 * The site uses the set `typo3/theme-camino` with the color mode toggle. Besides the distribution
 * it has two pages below "Packing List", which show the submenu, and German translations of the
 * start page and "Packing List" with their content.
 *
 * Backend users: "admin" (administrator) and "editor" (group "Editors": the content of the site in
 * English and German and the files of the distribution), both with the password "password".
 */
final class CaminoInstanceTest extends FunctionalTestCase
{
    use InstanceSnapshotTrait;
    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF-8'],
        'DE' => ['id' => 1, 'title' => 'Deutsch', 'locale' => 'de_DE.UTF-8'],
    ];

    protected array $coreExtensionsToLoad = ['impexp', 'theme_camino', 'rte_ckeditor', 'filelist', 'filemetadata', 'info', 'setup', 'belog', 'beuser', 'tstemplate', 'viewpage'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Camino on the TYPO3 Rust port (demo)',
        ],
    ];

    /** The content types the theme offers. */
    private const CONTENT_TYPES = [
        'text', 'textpic', 'camino_hero', 'camino_hero_small', 'camino_hero_text_only', 'camino_textteaser', 'camino_testimonial',
        'camino_author', 'camino_textmedia_teaser', 'camino_textmedia_teaser_grid', 'camino_linklist', 'camino_sociallinks',
    ];

    /** The tables of the content an editor changes. */
    private const EDITOR_TABLES = ['pages', 'tt_content', 'tx_themecamino_list_item', 'sys_file', 'sys_file_metadata', 'sys_file_reference'];

    /** German texts by the English header (or title) of the record, or "link" and its label. */
    private const TRANSLATIONS = [
        'pages' => [
            'Camino' => ['title' => 'Jakobsweg'],
            'Packing List' => ['title' => 'Packliste', 'slug' => '/packliste'],
        ],
        'tt_content' => [
            'Walk the Camino de Compostela' => ['header' => 'Unterwegs auf dem Jakobsweg', 'subheader' => 'Eine Reise der Entdeckung, der Geschichte und der Veränderung'],
            'What Is the Camino de Compostela?' => [
                'header' => 'Was ist der Jakobsweg?',
                'bodytext' => '<p>Der <strong>Jakobsweg</strong>, auf Spanisch <strong>Camino de Santiago</strong>, gehört zu den bekanntesten Pilgerwegen der Welt. Er führt zur Kathedrale von Santiago de Compostela im Nordwesten Spaniens, in der der Überlieferung nach der Apostel Jakobus begraben liegt.</p>'
                    . '<p>Auf dem Weg sind ganz unterschiedliche Menschen unterwegs:</p>'
                    . '<ul><li>Pilgerinnen, Pilger und spirituell Suchende</li><li>Wanderbegeisterte und Naturfreunde</li><li>Kulturreisende und Geschichtsinteressierte</li></ul>'
                    . '<p>Für viele ist er mehr als eine Reise: eine Erfahrung, die lange nach der Heimkehr nachwirkt.</p>',
            ],
            'The Main Camino Routes' => [
                'header' => 'Die wichtigsten Wege',
                'tx_themecamino_link_label' => 'Alle Wege vergleichen',
                'bodytext' => '<p>Der Jakobsweg ist ein Netz alter Pilgerwege, die alle zur Kathedrale von Santiago de Compostela führen. Ob über Gebirgspässe, an der Küste entlang oder durch sanfte Hügel: Jeder Weg hat seinen eigenen Charakter.</p>',
            ],
            'Why Walk the Camino?' => [
                'header' => 'Warum den Jakobsweg gehen?',
                'bodytext' => '<p><strong>Eine persönliche Reise</strong><br />Tag für Tag zu gehen schafft Raum zum Nachdenken, für Klarheit und Wachstum.</p>'
                    . '<p><strong>Geschichte und Kultur</strong><br />Römische Straßen, mittelalterliche Brücken und alte Kirchen säumen die Wege.</p>'
                    . '<p><strong>Gemeinschaft</strong><br />Freundschaften entstehen von selbst, und gemeinsame Mahlzeiten bleiben lange in Erinnerung.</p>'
                    . '<p><strong>Natur und Einfachheit</strong><br />Weinberge, Wälder, Pässe und raue Küsten laden dazu ein, zur Ruhe zu kommen.</p>',
            ],
            'What to Expect on the Camino' => [
                'header' => 'Was dich auf dem Weg erwartet',
                'bodytext' => '<p>Die Tagesetappen sind meist 15 bis 30 km lang und mit gelben Pfeilen und Jakobsmuscheln gut markiert. Unterkünfte gibt es viele, von einfachen Herbergen bis zu Hotels, und das Essen ist bodenständig und regional.</p>'
                    . '<p>Ein besonderes Training ist nicht nötig, nur Vorbereitung, Neugier und ein offenes Herz.</p>',
            ],
            'Preparing for the Camino' => [
                'header' => 'Die Vorbereitung',
                'bodytext' => '<p><strong>Die beste Zeit</strong></p><p>Im Frühling (April bis Juni) ist das Wetter mild und die Landschaft blüht, der Herbst (September und Oktober) ist kühler und ruhiger. Im Sommer ist es oft heiß und voll, der Winter ist still, aber anspruchsvoll.</p>'
                    . '<p><strong>Was in den Rucksack gehört</strong></p><p>Bequeme Schuhe, ein leichter Rucksack, wetterfeste Kleidung und der Pilgerausweis für die Stempel unterwegs.</p><p>Weniger ist mehr.</p>',
            ],
            'Santiago de Compostela' => [
                'header' => 'Santiago de Compostela',
                'bodytext' => '<p>Die Ankunft in <strong>Santiago de Compostela</strong> vergessen viele nie. Auf dem Platz vor der Kathedrale treffen sich Menschen aus aller Welt, um zu feiern und die Pilgermesse zu besuchen.</p>'
                    . '<p>Hier gibt es die <strong>Compostela</strong>, die Urkunde für den zurückgelegten Weg.</p>',
            ],
            'Start Your Camino' => [
                'header' => 'Mach dich auf den Weg',
                'bodytext' => '<p>Ob eine Woche oder einen Monat, allein oder mit Freunden: Es gibt keinen richtigen oder falschen Weg, nur deinen.</p><p>Buen Camino.<br />Deine Reise beginnt mit einem Schritt.</p>',
            ],
            'Packing List' => ['header' => 'Packliste', 'subheader' => 'für den Jakobsweg'],
            'Essential Items' => [
                'header' => 'Das Wichtigste',
                'bodytext' => '<ul><li><strong>Rucksack (35 bis 45 l):</strong> leicht, bequem und mit Regenhülle</li><li><strong>Wanderschuhe:</strong> gut eingelaufen und möglichst wasserdicht</li><li><strong>Sandalen:</strong> für den Abend und die Duschen der Herbergen</li><li><strong>Wandersocken:</strong> mehrere Paare aus Merinowolle oder Kunstfaser</li></ul>',
            ],
            'Clothing' => [
                'header' => 'Kleidung',
                'bodytext' => '<p>Leicht und schnell trocknend:</p><ul><li><strong>T-Shirts:</strong> 2 bis 3</li><li><strong>Leichte Hosen:</strong> 2</li><li><strong>Langarmhemd:</strong> 1, für Sonne und kühle Abende</li><li><strong>Fleecejacke:</strong> 1</li><li><strong>Regenjacke oder Poncho:</strong> in Galicien regnet es oft</li></ul>',
            ],
            'Toiletries' => [
                'header' => 'Körperpflege',
                'bodytext' => '<p>Kleine Größen genügen:</p><ul><li>Zahnbürste und Zahnpasta</li><li>Seife und Shampoo</li><li>Taschentücher</li><li>Schnell trocknendes Handtuch</li></ul>',
            ],
            'Extras' => [
                'header' => 'Kleine Helfer',
                'bodytext' => '<ul><li><strong>Sonnencreme:</strong> mindestens LSF 30</li><li><strong>Erste Hilfe:</strong> Pflaster und Blasenpflaster</li><li><strong>Trinkflasche:</strong> Brunnen gibt es an den meisten Wegen</li><li><strong>Stirnlampe:</strong> für frühe Starts</li></ul>',
            ],
            'Other Important Items' => [
                'header' => 'Außerdem wichtig',
                'bodytext' => '<ul><li><strong>Pilgerausweis:</strong> für Stempel und Herbergen</li><li><strong>Telefon und Ladegerät:</strong> für Navigation und Notfälle</li><li><strong>Bargeld:</strong> in kleinen Dörfern hilfreich</li><li><strong>Notizbuch und Stift:</strong> für die Erinnerungen</li></ul>',
            ],
            'Optional Items' => [
                'header' => 'Nach Wunsch',
                'bodytext' => '<ul><li>Kamera</li><li>Reiseführer oder Karte</li><li>Ohrstöpsel für die Schlafsäle</li><li>Rettungsdecke</li></ul>',
            ],
        ],
        'tx_themecamino_list_item' => [
            'Camino Francés' => ['text' => 'Der beliebteste Weg beginnt in Saint-Jean-Pied-de-Port, überquert die Pyrenäen und führt durch Nordspanien bis nach Santiago.', 'link_label' => 'Mehr'],
            'Camino Portugués' => ['text' => 'Von Lissabon oder Porto geht es durch Portugal nach Galicien, mit Blick auf die Küste und sanftem Profil.', 'link_label' => 'Mehr'],
            'Camino del Norte' => ['text' => 'Entlang der spanischen Nordküste: anspruchsvoller, ruhiger und mit weiten Ausblicken auf das Meer.', 'link_label' => 'Mehr'],
            'Camino Primitivo' => ['text' => 'Der älteste Weg führt durch die Berge und Wälder Asturiens und Galiciens.', 'link_label' => 'Mehr'],
            'Camino Inglés & Other Routes' => ['header' => 'Camino Inglés und andere Wege', 'text' => 'Weniger bekannte Wege für alle, die nur wenig Zeit haben.', 'link_label' => 'Mehr'],
            'link Packing List' => ['link_label' => 'Packliste'],
        ],
    ];

    /** German texts of the elements without a header, in their order on the page. */
    private const TEXTS_WITHOUT_HEADER = [
        '<p>Auf dem Jakobsweg zählt jedes Gramm. Diese Packliste hilft bei der Vorbereitung, damit unterwegs nur noch der Weg wichtig ist.</p>',
        '<p>Das Wichtigste ist, <strong>leicht zu packen</strong>: Alles wird Hunderte Kilometer auf dem Rücken getragen. Im Zweifel bleibt es zu Hause.</p>',
    ];

    #[Test]
    public function writeSnapshot(): void
    {
        $hash = GeneralUtility::makeInstance(PasswordHashFactory::class)->getDefaultHashInstance('BE')->getHashedPassword('password');
        $this->insert('be_users', ['uid' => 1, 'username' => 'admin', 'password' => $hash, 'admin' => 1, 'realName' => 'Admin', 'email' => 'admin@example.com', 'lang' => 'default', 'options' => 3]);
        $this->insert('be_users', ['uid' => 2, 'username' => 'editor', 'password' => $hash, 'usergroup' => '1', 'realName' => 'Editor', 'email' => 'editor@example.com', 'lang' => 'default', 'options' => 3]);
        $GLOBALS['BE_USER'] = $this->setUpBackendUser(1);
        $GLOBALS['LANG'] = $this->get(LanguageServiceFactory::class)->create('en');

        $this->provideStorage();
        $import = $this->get(ImportExportUtility::class);
        $import->importT3DFile($this->get(PackageManager::class)->getPackage('theme_camino')->getPackagePath() . 'Initialisation/data.xml', 0);
        self::assertFalse($import->getImport()->hasErrors(), implode("\n", $import->getImport()->getErrorLog()));
        $this->writeSiteConfiguration(
            'camino',
            $this->buildSiteConfiguration(1, '/'),
            [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
            ],
            [],
            ['typo3/theme-camino'],
        );
        $this->provideSubPages();
        $this->translate();
        $this->provideEditors();

        $target = rtrim(ORIGINAL_ROOT, '/') . '/var/camino-instance';
        GeneralUtility::rmdir($target, true);
        GeneralUtility::mkdir_deep($target . '/typo3conf/sites/camino');
        GeneralUtility::mkdir_deep($target . '/typo3temp');
        (new Filesystem())->mirror($this->instancePath . '/fileadmin', $target . '/fileadmin');
        copy($this->instancePath . '/typo3conf/sites/camino/config.yaml', $target . '/typo3conf/sites/camino/config.yaml');
        file_put_contents($target . '/typo3conf/sites/camino/settings.yaml', "camino:\n  darkLightToggle:\n    type: ThreeButtons\n");
        // The theme has no favicon, which browsers would miss at /favicon.ico
        file_put_contents($target . '/typo3conf/sites/camino/setup.typoscript', "page.shortcutIcon = EXT:theme_camino/Resources/Public/Icons/Extension.svg\n");
        $this->writeInstance($target);
    }

    /**
     * The import and its extension are no part of the instance: its module is not ported.
     */
    private function omittedPackages(): array
    {
        return ['json_response', 'private_container', 'impexp'];
    }

    private function insert(string $table, array $fields): int
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable($table);
        $connection->insert($table, $fields);
        return (int)$connection->lastInsertId();
    }

    /**
     * The records with the given values, hidden ones included.
     */
    private function rows(string $table, array $identifiers = []): array
    {
        $queryBuilder = $this->get(ConnectionPool::class)->getQueryBuilderForTable($table);
        $queryBuilder->getRestrictions()->removeAll();
        $queryBuilder->select('*')->from($table)->orderBy('uid');
        foreach ($identifiers + ['deleted' => 0] as $field => $value) {
            $queryBuilder->andWhere($queryBuilder->expr()->eq($field, $queryBuilder->createNamedParameter($value)));
        }
        return $queryBuilder->executeQuery()->fetchAllAssociative();
    }

    private function provideStorage(): void
    {
        GeneralUtility::rmdir($this->instancePath . '/fileadmin', true);
        GeneralUtility::mkdir_deep($this->instancePath . '/fileadmin/user_upload');
        // A storage of its own: StorageRepository would otherwise create one and probe the case
        // sensitivity of the file system
        $this->insert('sys_file_storage', [
            'uid' => 1,
            'pid' => 0,
            'name' => 'fileadmin',
            'driver' => 'Local',
            'configuration' => '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sDEF"><language index="lDEF">'
                . '<field index="basePath"><value index="vDEF">fileadmin/</value></field>'
                . '<field index="pathType"><value index="vDEF">relative</value></field>'
                . '<field index="caseSensitive"><value index="vDEF">1</value></field>'
                . '</language></sheet></data></T3FlexForms>',
            'is_default' => 1,
            'is_browsable' => 1,
            'is_public' => 1,
            'is_writable' => 1,
            'is_online' => 1,
        ]);
    }

    private function process(array $data, array $commands = []): void
    {
        $dataHandler = GeneralUtility::makeInstance(DataHandler::class);
        $dataHandler->start($data, $commands);
        $dataHandler->process_datamap();
        $dataHandler->process_cmdmap();
        self::assertSame([], $dataHandler->errorLog);
    }

    /**
     * The distribution has no page with subpages in the menu.
     */
    private function provideSubPages(): void
    {
        $parent = $this->rows('pages', ['slug' => '/packing-list'])[0]['uid'];
        $data = [];
        foreach ([
            'NEWweather' => ['Weather on the Way', 'Rain is common in Galicia at any time of the year, while the Meseta is hot and dry in summer.'],
            'NEWbackpack' => ['Choosing a Backpack', 'Try it on with some weight in it: most of the load belongs on the hips, not on the shoulders.'],
        ] as $id => [$title, $text]) {
            $data['pages'][$id] = ['pid' => $parent, 'title' => $title, 'hidden' => 0];
            $data['tt_content'][$id . 'hero'] = ['pid' => $id, 'CType' => 'camino_hero_text_only', 'colPos' => 2, 'header' => $title, 'header_layout' => 1];
            $data['tt_content'][$id . 'text'] = ['pid' => $id, 'CType' => 'text', 'colPos' => 0, 'bodytext' => '<p>' . $text . '</p>', 'frame_class' => 'default'];
        }
        $this->process($data);
    }

    private function translate(): void
    {
        $uids = [];
        foreach (['/', '/packing-list'] as $slug) {
            $uids[] = $this->rows('pages', ['slug' => $slug])[0]['uid'];
        }
        $this->process([], ['pages' => array_fill_keys($uids, ['localize' => 1])]);
        $commands = [];
        foreach ($this->rows('tt_content') as $element) {
            if (in_array($element['pid'], $uids, true)) {
                $commands['tt_content'][$element['uid']] = ['localize' => 1];
            }
        }
        $this->process([], $commands);

        $data = [];
        $texts = self::TEXTS_WITHOUT_HEADER;
        foreach (['pages' => 'l10n_parent', 'tt_content' => 'l18n_parent', 'tx_themecamino_list_item' => 'l10n_parent'] as $table => $parentField) {
            $translations = $this->rows($table, ['sys_language_uid' => 1]);
            $parents = array_column($this->rows($table), null, 'uid');
            usort($translations, static fn(array $a, array $b): int => ($parents[$a[$parentField]]['sorting'] ?? 0) <=> ($parents[$b[$parentField]]['sorting'] ?? 0));
            foreach ($translations as $translation) {
                $parent = $parents[$translation[$parentField]];
                $name = $parent['title'] ?? (string)$parent['header'];
                if ($name === '' && $table === 'tx_themecamino_list_item') {
                    $name = 'link ' . $parent['link_label'];
                }
                // Localized records are hidden and their texts start with a prefix
                $fields = ['hidden' => 0];
                foreach (['header', 'subheader', 'bodytext', 'text', 'link_label', 'tx_themecamino_link_label'] as $field) {
                    if (is_string($parent[$field] ?? null)) {
                        $fields[$field] = $parent[$field];
                    }
                }
                if ($table === 'tt_content' && $name === '' && $parent['CType'] === 'text') {
                    $fields['bodytext'] = array_shift($texts);
                }
                $data[$table][$translation['uid']] = array_replace($fields, self::TRANSLATIONS[$table][$name] ?? []);
            }
        }
        self::assertSame([], $texts);
        $this->process($data);
    }

    private function provideEditors(): void
    {
        $mounts = [];
        foreach (['Camino' => '1:/camino/', 'User uploads' => '1:/user_upload/'] as $title => $identifier) {
            $mounts[] = $this->insert('sys_filemounts', ['pid' => 0, 'title' => $title, 'identifier' => $identifier]);
        }
        $excludeFields = [];
        foreach (self::EDITOR_TABLES as $table) {
            foreach ($GLOBALS['TCA'][$table]['columns'] as $field => $configuration) {
                if (($configuration['exclude'] ?? false) && !in_array($field, ['TSconfig', 'tsconfig_includes'], true)) {
                    $excludeFields[] = $table . ':' . $field;
                }
            }
        }
        $this->insert('be_groups', [
            'uid' => 1,
            'pid' => 0,
            'title' => 'Editors',
            'groupMods' => 'web_layout,records,page_preview,media_management,user_setup,about',
            'tables_select' => implode(',', self::EDITOR_TABLES),
            'tables_modify' => implode(',', self::EDITOR_TABLES),
            'pagetypes_select' => '1,3,4,254',
            'db_mountpoints' => '1',
            'non_exclude_fields' => implode(',', $excludeFields),
            'explicit_allowdeny' => 'tt_content:CType:' . implode(',tt_content:CType:', self::CONTENT_TYPES),
            'allowed_languages' => '0,1',
            'file_mountpoints' => implode(',', $mounts),
            'file_permissions' => 'readFolder,writeFolder,addFolder,renameFolder,moveFolder,copyFolder,deleteFolder,'
                . 'readFile,writeFile,addFile,renameFile,replaceFile,moveFile,copyFile,deleteFile',
        ]);
        // All permissions of the page tree but deleting pages
        $this->get(ConnectionPool::class)->getConnectionForTable('pages')
            ->update('pages', ['perms_userid' => 1, 'perms_groupid' => 1, 'perms_user' => 31, 'perms_group' => 27, 'perms_everybody' => 0], ['deleted' => 0]);
    }
}
