<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Form;

use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\RustOracle\Backend\FormEngineFilesOracleTest;
use TYPO3\CMS\RustOracle\Extbase\ExtbaseRecording;

require_once __DIR__ . '/../../backend/oracle/FormEngineFilesOracleTest.php';
require_once __DIR__ . '/../../extbase/oracle/ExtbaseRecording.php';

/**
 * Records the content element of the form framework in the edit form: the list of forms and the fields that override
 * finishers, for users who see different forms, and what is saved.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/form/oracle/FormContentElementOracleTest.php
 */
class FormContentElementOracleTest extends FormEngineFilesOracleTest
{
    use ExtbaseRecording;

    protected const FIXTURE = '../../../form/tests/fixtures/form-content-element.json';

    protected const FORM_FILES = [
        'form_definitions/contact.form.yaml' => <<<'YAML'
            type: Form
            identifier: contact-file
            label: 'Contact "file"'
            prototypeName: standard
            finishers:
              -
                identifier: EmailToReceiver
                options:
                  subject: 'New: {subject}'
                  recipients:
                    receiver@example.com: Receiver
                    0123@example.com: ''
                  senderAddress: '{email}'
                  senderName: '0'
                  format: html
                  attachUploads: true
                  translation:
                    language: ''
              -
                identifier: Redirect
                options:
                  pageUid: 1
              -
                identifier: Unknown
              -
                identifier: DeleteUploads
            renderables:
              -
                type: Page
                identifier: page-1
                label: Step
                renderables:
                  -
                    type: Email
                    identifier: email
                    label: 'Your email'
            YAML,
        'form_definitions/plain.form.yaml' => "type: Form\nidentifier: plain\nlabel: Plain\nrenderables: []\n",
        'form_definitions/team/team.form.yaml' => "type: Form\nidentifier: team\nlabel: Team\nprototypeName: standard\nfinishers: []\n",
        'form_definitions/twice.form.yaml' => "type: Form\nidentifier: contact\nlabel: 'Contact twice'\n",
        'form_definitions/broken.form.yaml' => "type: Form\nidentifier: broken\nlabel: Broken\nfinishers: [\n",
        'form_definitions/prototype.form.yaml' => "type: Form\nidentifier: prototype\nlabel: 'Other prototype'\nprototypeName: missing\nfinishers:\n  - { identifier: Redirect }\n",
        'form_definitions/other.yaml' => "type: Form\nidentifier: other\nlabel: Other\n",
        'form_definitions/noform.form.yaml' => "identifier: noform\nlabel: 'No form'\n",
        'secret/hidden.form.yaml' => "type: Form\nidentifier: hidden\nlabel: Hidden\n",
    ];

    protected const OBSERVED_TABLES = [
        'form_definition' => ['*', 'uid'],
    ] + parent::OBSERVED_TABLES;

    protected const CONTACT = '1:/form_definitions/contact.form.yaml';

    protected const SURVEY = 'EXT:form_oracle/Resources/Private/Forms/survey.form.yaml';

    protected function setUp(): void
    {
        array_push($this->coreExtensionsToLoad, 'form', 'felogin');
        $this->testExtensionsToLoad[] = 'crates/form/oracle/Extensions/form_oracle';
        parent::setUp();
    }

    protected function provideInstance(): void
    {
        parent::provideInstance();
        $this->importCSVDataSet(__DIR__ . '/Fixtures/backend.csv');
        foreach (static::FORM_FILES as $file => $content) {
            GeneralUtility::mkdir_deep(dirname($this->instancePath . '/fileadmin/' . $file));
            file_put_contents($this->instancePath . '/fileadmin/' . $file, $content);
        }
        $this->touchFiles();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('tt_content');
        // The groups of the users of these recordings do not own the page
        $connection->update('pages', ['perms_everybody' => 27], ['uid' => 1]);
        foreach ([
            101 => self::flexForm(self::CONTACT, ''),
            102 => self::flexForm(self::CONTACT, '1', ['EmailToReceiver' => ['senderAddress' => 'stored@example.com', 'format' => 'plaintext']]),
            103 => self::flexForm('1', '1'),
            104 => self::flexForm(self::SURVEY, '1', ['Redirect' => ['pageUid' => '2']], 'survey'),
            105 => self::flexForm('1:/form_definitions/missing.form.yaml', '1'),
            106 => '',
            107 => self::flexForm('1:/secret/hidden.form.yaml', '1'),
            108 => self::flexForm('3', '1'),
            109 => self::flexForm('4', '1'),
            110 => self::flexForm('1:/form_definitions/broken.form.yaml', '1'),
            111 => self::flexForm('1:/form_definitions/prototype.form.yaml', '1'),
            112 => self::flexForm('2', '1'),
            113 => 'no XML',
            114 => self::flexForm(self::CONTACT, '1'),
        ] as $uid => $flexForm) {
            $connection->insert('tt_content', [
                'uid' => $uid, 'pid' => 1, 'sorting' => $uid * 256, 'CType' => 'form_formframework', 'header' => 'Form ' . $uid,
                'pi_flexform' => $flexForm, 'tstamp' => 1700000000, 'crdate' => 1700000000,
            ]);
        }
        // Another plugin with the values of a form
        $connection->update('tt_content', ['CType' => 'felogin_login'], ['uid' => 114]);
    }

    protected static function sheet(string $form, string $identifier, string $finisher): string
    {
        return md5($form . 'standard' . $identifier . $finisher);
    }

    protected static function flexForm(string $form, string $override, array $finishers = [], string $identifier = 'contact-file'): string
    {
        $field = static fn(string $name, string $value): string => '<field index="' . $name . '"><value index="vDEF">' . htmlspecialchars($value) . '</value></field>';
        $sheets = '<sheet index="sDEF"><language index="lDEF">' . $field('settings.persistenceIdentifier', $form) . $field('settings.overrideFinishers', $override) . '</language></sheet>';
        foreach ($finishers as $finisher => $options) {
            $fields = '';
            foreach ($options as $name => $value) {
                $fields .= $field('settings.finishers.' . $finisher . '.' . $name, $value);
            }
            $sheets .= '<sheet index="' . self::sheet($form, $identifier, $finisher) . '"><language index="lDEF">' . $fields . '</language></sheet>';
        }
        return '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data>' . $sheets . '</data></T3FlexForms>';
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['confVars']['EXTCONF']['extbase'] = $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['extbase'];
        $environment['persistenceClasses'] = self::persistenceClasses($this->get(PackageManager::class));
        $options = $GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS'];
        foreach (['processDatamapClass', 'processCmdmapClass', 'checkModifyAccessList'] as $list) {
            $environment['dataHandlerHooks'][$list] = array_values($options['t3lib/class.t3lib_tcemain.php'][$list] ?? []);
        }
        $environment['evaluations'] = $options['tce']['formevals'];
        return $environment;
    }

    protected static function start(string $username): array
    {
        $https = 'https://localhost';
        return [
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
            ['GET', $https . '/typo3/module/content/records?token={token:/typo3/module/content/records}&id=1', ['headers' => ['Referer' => $https . '/typo3/main'], 'compare' => false]],
        ];
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $referer = ['headers' => ['Referer' => $https . '/typo3/main']];
        $edit = static fn(int $uid): array => ['GET', $https . '/typo3/record/edit?token={token:/typo3/record/edit}&edit%5Btt_content%5D%5B' . $uid . '%5D=edit&returnUrl=/typo3/main', $referer];
        $save = static fn(int $uid, array $sheets): array => ['POST', $https . '{formAction}', $referer + ['body' => [
            'data' => ['tt_content' => [$uid => ['pi_flexform' => ['data' => array_map(
                static fn(array $fields): array => ['lDEF' => array_map(static fn(mixed $value): array => ['vDEF' => $value], $fields)],
                $sheets
            )]]]],
            'returnUrl' => '/typo3/main',
            'popViewId' => '{popViewId}',
            'closeDoc' => '0',
            'doSave' => '1',
            '_savedok' => '1',
            'returnNewPageId' => '0',
        ]]];
        $follow = ['GET', $https . '{location}', $referer];
        $sender = static fn(string $address): array => $save(102, [
            'sDEF' => ['settings.persistenceIdentifier' => self::CONTACT, 'settings.overrideFinishers' => '1'],
            self::sheet(self::CONTACT, 'contact-file', 'EmailToReceiver') => [
                'settings.finishers.EmailToReceiver.senderAddress' => $address,
                'settings.finishers.EmailToReceiver.subject' => ' Trimmed <b>? ',
                'settings.finishers.EmailToReceiver.unknown' => 'Not in the form',
            ],
        ]);
        $steps = [
            ...array_map($edit, range(101, 114)),
            $edit(102),
            $sender('changed@example.com'),
            $follow,
            $sender('no email'),
            $sender('{email}'),
            $sender('{}'),
            $sender('{a}{b}'),
            $sender(' spaces@example.com '),
            $sender(''),
            $edit(106),
            $save(106, ['sDEF' => ['settings.persistenceIdentifier' => self::CONTACT]]),
            $follow,
            $save(106, ['sDEF' => ['settings.persistenceIdentifier' => self::CONTACT, 'settings.overrideFinishers' => '1']]),
            $follow,
            $save(106, ['sDEF' => ['settings.persistenceIdentifier' => '1', 'settings.overrideFinishers' => '1']]),
            $follow,
            $save(106, ['sDEF' => ['settings.persistenceIdentifier' => self::SURVEY]]),
            $save(106, ['sDEF' => ['settings.persistenceIdentifier' => '1:/form_definitions/missing.form.yaml']]),
            $save(106, ['sDEF' => ['settings.persistenceIdentifier' => '1:/secret/hidden.form.yaml']]),
            $save(106, ['sDEF' => ['settings.persistenceIdentifier' => '']]),
        ];
        foreach (['admin', 'forms', 'reader', 'nomount'] as $user) {
            yield $user => [[...self::start($user), ...$steps]];
        }
    }
}
