<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Http\UploadedFile;
use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/FormFrontendOracleTest.php';

/**
 * Records what happens with submitted forms: uploads and the finishers with their mails, rows,
 * messages and redirects.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/form/oracle/FormSubmissionOracleTest.php
 */
class FormSubmissionOracleTest extends FormFrontendOracleTest
{
    protected const FIXTURE = '../../../form/tests/fixtures/submission.json';

    private const FILES = 'crates/form/oracle/Fixtures/uploads/';

    protected function setUp(): void
    {
        $this->configurationToUseInTestInstance['MAIL'] = [
            'transport' => 'mbox',
            'transport_mbox_file' => self::mbox(),
            'defaultMailFromAddress' => 'typo3@example.com',
            'defaultMailFromName' => 'TYPO3 Oracle',
        ];
        parent::setUp();
    }

    private static function mbox(): string
    {
        return static::getInstancePath() . '/typo3temp/var/log/mails.mbox';
    }

    protected function importFixtures(): void
    {
        GeneralUtility::mkdir_deep(dirname(self::mbox()));
        @unlink(self::mbox());
        parent::importFixtures();
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['confVars']['MAIL'] = $GLOBALS['TYPO3_CONF_VARS']['MAIL'];
        return $environment;
    }

    protected function observedTables(): array
    {
        $rows = fn(string $query): array => $this->connection()->executeQuery($query)->fetchAllAssociative();
        $stored = [];
        $directory = $this->instancePath . '/fileadmin/';
        if (is_dir($directory)) {
            foreach (new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($directory, \FilesystemIterator::SKIP_DOTS), \RecursiveIteratorIterator::SELF_FIRST) as $file) {
                $stored[] = substr($file->getPathname(), strlen($directory)) . ($file->isDir() ? '/' : ' ' . sha1_file($file->getPathname()));
            }
        }
        return parent::observedTables() + [
            'mails' => is_file(self::mbox()) ? file_get_contents(self::mbox()) : '',
            'submissions' => $rows('SELECT * FROM tx_rustoracleformfrontend_submission ORDER BY uid'),
            'plain' => $rows('SELECT * FROM tx_rustoracleformfrontend_plain ORDER BY name, value'),
            'files' => $rows('SELECT uid, storage, type, missing, identifier, extension, mime_type, name, sha1, size FROM sys_file ORDER BY uid'),
            'stored' => $stored,
        ];
    }

    /**
     * As in the trait, and with an error of the upload.
     */
    protected function uploadedFiles(array $files): array
    {
        $uploaded = [];
        foreach (array_values($files) as $index => $file) {
            $path = Environment::getPublicPath() . '/typo3temp/upload-' . $index;
            GeneralUtility::mkdir_deep(dirname($path));
            copy(rtrim(ORIGINAL_ROOT, '/') . '/' . $file['source'], $path);
            touch($path, 1733400000);
            clearstatcache();
            $object = new UploadedFile($path, (int)filesize($path), $file['error'] ?? UPLOAD_ERR_OK, $file['name'], 'application/octet-stream');
            $names = [];
            parse_str(array_keys($files)[$index] . '=file', $names);
            array_walk_recursive($names, static function (mixed &$value) use ($object): void {
                $value = $object;
            });
            $uploaded = array_merge_recursive($uploaded, $names);
        }
        return $uploaded;
    }

    private const ALERT = 'role="alert"';
    private const SECOND = '<h2>Second</h2>';
    private const SUMMARY = '<legend>Summary</legend>';
    private const SUBMITTED = 'The form has been submitted.';
    private const FAILED = 'Your form could not be submitted';

    /**
     * What has to happen, by the name of the scenario; the first pattern that fits counts. By step:
     * the text of the answer, "!" and a text it must not have, or the code of an exception. By table:
     * the number of its rows at the end, for "stored" and "mails" a text or "!" and a text.
     */
    private const EXPECTED = [
        // Uploads
        'one file' => [1 => self::SECOND, 2 => 'text.txt', 3 => self::SECOND, 4 => 'file:2', 5 => self::SECOND, 6 => 'text.txt', 7 => '!<form', 'files' => 1, 'stored' => '/text.txt '],
        'files with an error on the page' => [1 => 'eID=dumpFile', 2 => self::SECOND, 3 => 'pixel.png', 'files' => 2],
        'another file instead' => [1 => self::ALERT, 2 => self::SECOND, 3 => 'other.txt', 'files' => 2],
        'an image' => [1 => self::SECOND, 2 => 'pixel.png', 4 => 'pixel.png', 'files' => 1],
        'several files' => [1 => self::SECOND, 2 => 'other.txt', 5 => self::SECOND, 6 => 'third.txt', 'files' => 2, 'stored' => '!/text.txt '],
        'one of several files again' => [1 => self::ALERT, 2 => self::SECOND, 3 => 'text.txt', 'files' => 1],
        'files of two visitors' => [1 => self::SECOND, 3 => self::SECOND, 'files' => 2],
        'a file that is gone from the disk' => [1 => self::ALERT, 2 => self::SECOND, 3 => '!text.txt'],
        'files are removed' => [1 => self::ALERT, 2 => self::SECOND, 3 => '!text.txt', 'files' => 0, 'stored' => '!/form_'],
        'removal of a file that may not be removed' => [1 => self::ALERT, 2 => self::SECOND, 3 => 'text.txt', 'files' => 2],
        'upload of a file of the right size' => [1 => self::SECOND, 2 => 'text.txt', 'files' => 1],
        'upload of an SVG with a script' => [1 => self::SECOND, 2 => 'script.svg', 'files' => 1],
        'upload of a path as name' => [1 => self::SECOND, 'files' => 1, 'stored' => '/.._.._.._evil.txt '],
        'upload of a hidden file' => [1 => self::ALERT, 'files' => 0, 'stored' => '!htaccess'],
        'upload of umlauts and blanks' => [1 => self::SECOND, 'files' => 1],
        'upload of markup in the name' => [1 => self::SECOND, 2 => '!<script>', 'files' => 1],
        'upload of text as PDF' => [1 => self::SECOND, 2 => 'text.pdf', 'files' => 1],
        'upload of PDF as text' => [1 => self::SECOND, 2 => 'text.txt', 'files' => 1],
        'upload of a file that is counted' => [1 => self::ALERT, 'files' => 0],
        'upload of a file for a text' => [1 => 0, 'files' => 0],
        'upload of a list for one file' => [1 => self::SECOND, 'files' => 1],
        'upload of one file for a list' => [1 => self::SECOND, 'files' => 1],
        'upload of one wrong of several' => [1 => self::ALERT, 'files' => 1],
        'upload of *' => [1 => self::ALERT, 'files' => 0, 'stored' => '!/text'],
        'upload with the error 4' => [1 => self::SECOND, 'files' => 0],
        'upload with the error *' => [1 => self::ALERT, 'files' => 0],
        'types without restriction' => [1 => self::SECOND, 2 => 'text.txt', 'files' => 1],
        'a new folder' => [1 => self::SECOND, 'files' => 1, 'stored' => 'user_upload/form_'],
        'a signed pointer to a file of the editors' => [1 => self::SECOND, 2 => 'readme.txt', 'files' => 1],
        'a pointer as list' => [1 => 0],
        'a pointer with*' => [1 => 1480024933, 'files' => 1],
        'a pointer *' => [1 => self::SECOND, 2 => '!readme.txt', 'files' => 1],
        'file information as text' => [1 => 0, 'files' => 1],
        'file information without error' => [1 => self::SECOND, 2 => '!root:', 'files' => 1],
        'a text instead of a file' => [1 => self::SECOND, 2 => '!root:', 'files' => 1],
        'submitted files as text' => [1 => 0, 'files' => 1],
        'a deletion as list' => [1 => 0, 'files' => 1],
        'a deletion without signature' => [1 => self::SECOND, 'files' => 1, 'stored' => 'readme.txt '],
        'a required file is gone on the next page' => [1 => self::SECOND, 2 => self::ALERT, 3 => self::SECOND, 4 => self::SUMMARY, 5 => '!<form'],
        'a required file is gone at the end' => [2 => self::SUMMARY, 3 => self::ALERT],
        'a required file is gone on the way back' => [2 => self::SUMMARY, 3 => self::ALERT, 4 => self::ALERT],
        'a required file is gone and replaced' => [2 => 'text.txt', 3 => self::SECOND],
        'an optional file is gone' => [1 => self::SECOND, 2 => 'third.txt', 3 => '!<form'],
        'a file that is gone before the end' => [1 => self::SECOND, 2 => self::SUMMARY],
        // Confirmation
        'confirmation without options' => [1 => self::SUBMITTED],
        'confirmation with values' => [1 => 'Person &amp; more', 'submissions' => 0],
        'confirmation with a rich text' => [1 => 'Thank <b>you</b>'],
        'confirmation of a hidden content element' => [1 => '!Hidden content'],
        'confirmation of a content element*' => [1 => 'Text of the content element'],
        'confirmation with another object' => [1 => '<em>20</em>'],
        'confirmation with variables' => [1 => 'contact-10 Ada Lovelace'],
        'confirmation with an unknown object' => [1 => self::FAILED],
        'confirmation without template' => [1 => self::FAILED],
        'two confirmations' => [1 => 'Three'],
        'disabled finisher' => [1 => 'Two'],
        'an error ends the finishers' => [1 => '!Three'],
        'an error with its own message' => [1 => 'Sorry, '],
        'unknown finisher' => [0 => 1328709784],
        'closure without function' => [1 => self::SUBMITTED],
        'closure as text' => [1 => self::FAILED],
        'finishers with labels' => [2 => 'Not translated A of the form'],
        // Redirect
        'redirect to an unknown page' => [1 => 'location: http://website.local/', 'plain' => 0],
        'redirect with hostile values' => [1 => 'location: http://website.local/thanks?', 'plain' => 0],
        'redirect in German' => [1 => 'location: http://website.local/de/', 'plain' => 0],
        'redirect*' => [1 => 'location: http://website.local/', 'plain' => 0],
        // Flash messages
        'flash message without code' => [1 => 0],
        'flash message without body' => [1 => self::FAILED],
        'flash message' => [1 => 'Thank you, Person &amp; more'],
        'flash message with arguments' => [1 => 'A 100%s and 7'],
        'flash message of *' => [1 => 'Body'],
        // Database
        'row of the values' => [1 => 'Row 1', 'submissions' => 1],
        'row of a table without TCA' => [1 => 'Row ', 'plain' => 1],
        'row of hostile values' => [1 => 'Row ', 'submissions' => 1],
        'row *' => [1 => 'Row 1', 'submissions' => 1],
        'several rows' => [1 => 'Row 1', 'submissions' => 1, 'plain' => 1],
        'update without condition' => [1 => self::FAILED, 'submissions' => 2],
        'update *' => [1 => 'Row ', 'submissions' => 2],
        'unknown *' => [1 => self::FAILED, 'submissions' => 0],
        'nothing to save' => [1 => 'Row ', 'plain' => 0],
        // Mails
        'mail with hostile values' => [1 => 'Sent', 'mails' => 'eve@example.com'],
        'mail to several addresses of a value' => [1 => self::FAILED, 'mails' => ''],
        'mail to addresses of a list' => [1 => 0, 'mails' => ''],
        'mail with an invalid sender' => [1 => 0, 'mails' => ''],
        'mail without an element' => [1 => 'Sent', 'mails' => '!Only for the page'],
        'mail without files' => [1 => 'Sent', 'mails' => '!Content-Disposition', 'files' => 1],
        'files are deleted at the end' => [1 => self::SECOND, 2 => self::SUMMARY, 3 => self::SUBMITTED, 'mails' => 'Content-Disposition: attachment', 'submissions' => 1, 'files' => 0, 'stored' => '!/form_'],
        'mail with files' => [1 => self::SECOND, 2 => self::SUMMARY, 3 => '!<form', 'mails' => 'Content-Disposition: attachment', 'submissions' => 1, 'files' => 4],
        'mail without *' => [1 => self::FAILED, 'mails' => ''],
        'mail that cannot be sent' => [1 => self::FAILED, 'mails' => ''],
        'mail with a listener: modify' => [1 => 'Sent', 'mails' => 'Subject: Subject of the listener for Ada Lovelace'],
        'mail*' => [1 => 'Sent', 'mails' => 'Subject: '],
        // Placeholders
        'value that is a placeholder of an object' => [1 => self::FAILED],
        'value with braces' => [1 => '{}{{a}{'],
        'value*' => [1 => 'Hello ', 'submissions' => 0],
        'only a value that is a placeholder' => [1 => 'ada@example.com'],
        'placeholders of the state' => [1 => 'Person &amp; more'],
        'list with a list in a text' => [1 => 0],
        'list in a text' => [1 => 'Red, unknown, Red, unknown'],
        'list as text' => [1 => '!Red'],
        'date as text' => [1 => '2025'],
        'date without value' => [1 => '|'],
        // FlexForm
        'options of the content element: 1' => [1 => 'From the <b>editor</b>', 'mails' => 'Subject: Subject of the editor'],
        'options of the content element: 0' => [1 => 'Label of the finisher', 'mails' => 'Subject: Subject of the form'],
    ];

    /** Only SQLite takes any text for a number, and PostgreSQL not even an empty one. */
    private const EXPECTED_ON_SERVERS = ['row of a text for a number' => [1 => self::FAILED, 'submissions' => 0]];
    private const EXPECTED_ON_POSTGRESQL = ['row of empty values' => [1 => self::FAILED, 'submissions' => 0]];

    protected function assertRecorded(array $steps): void
    {
        $platform = $this->connection()->getDatabasePlatform();
        $ofSystem = $platform instanceof \Doctrine\DBAL\Platforms\SQLitePlatform ? [] : self::EXPECTED_ON_SERVERS;
        $ofSystem += $platform instanceof \Doctrine\DBAL\Platforms\PostgreSQLPlatform ? self::EXPECTED_ON_POSTGRESQL : [];
        foreach ($ofSystem + self::EXPECTED as $pattern => $expected) {
            if (fnmatch($pattern, (string)$this->dataName())) {
                foreach ($expected as $where => $what) {
                    $this->assertExpected($steps, $where, $what);
                }
                return;
            }
        }
        self::fail('Nothing is expected of this scenario.');
    }

    private function assertExpected(array $steps, int|string $where, int|string $what): void
    {
        if (is_int($where)) {
            $response = $steps[$where]['response'];
            if (is_int($what)) {
                self::assertSame($what, $response['exception']['code'] ?? null, 'step ' . $where);
                return;
            }
            self::assertArrayNotHasKey('exception', $response, 'step ' . $where . ': ' . ($response['exception']['message'] ?? ''));
            $actual = $response['body'];
            foreach ($response['headers'] as $name => $values) {
                $actual .= "\n" . $name . ': ' . implode(', ', $values);
            }
        } else {
            $table = end($steps)['database'][$where];
            if ($where === 'files') {
                // Not the "index.html" of the folder.
                $table = array_filter($table, static fn(array $file): bool => $file['name'] !== 'index.html');
            }
            if (is_int($what)) {
                self::assertCount($what, $table, $where);
                return;
            }
            $actual = is_array($table) ? implode("\n", $table) : $table;
            if ($what === '') {
                self::assertSame('', $actual, $where);
                return;
            }
        }
        if ($what[0] === '!') {
            self::assertStringNotContainsString(substr($what, 1), $actual, $where . '');
        } else {
            self::assertStringContainsString($what, $actual, $where . '');
        }
    }

    public static function scenarios(): \Generator
    {
        yield from self::uploadScenarios();
        yield from self::confirmationScenarios();
        yield from self::redirectScenarios();
        yield from self::flashMessageScenarios();
        yield from self::mailScenarios();
        yield from self::placeholderScenarios();
        yield from self::flexFormScenarios();
    }

    /**
     * A form of the database with these finishers.
     *
     * @return list<string>
     */
    private static function form(array $finishers, array $options = [], array $sheets = []): array
    {
        $form = array_replace_recursive([
            'type' => 'Form', 'identifier' => 'contact', 'label' => 'Contact', 'prototypeName' => 'standard',
            'renderingOptions' => ['honeypot' => ['enable' => false]],
            'finishers' => $finishers,
            'renderables' => [
                ['type' => 'Page', 'identifier' => 'page', 'label' => 'Page', 'renderables' => [
                    ['type' => 'Text', 'identifier' => 'name', 'label' => 'Name'],
                    ['type' => 'Text', 'identifier' => 'email', 'label' => 'Email <b>address</b>'],
                    ['type' => 'Textarea', 'identifier' => 'message', 'label' => 'Message'],
                    ['type' => 'SingleSelect', 'identifier' => 'kind', 'label' => 'Kind', 'properties' => ['options' => ['p' => 'Person & more', 'c' => 'Company']]],
                    ['type' => 'MultiCheckbox', 'identifier' => 'colors', 'label' => 'Colors', 'properties' => ['options' => ['r' => 'Red', 'g' => 'Green & light', 'b' => 'Blue']]],
                    ['type' => 'Date', 'identifier' => 'day', 'label' => 'Day'],
                    ['type' => 'Checkbox', 'identifier' => 'accept', 'label' => 'Accept'],
                    ['type' => 'Fieldset', 'identifier' => 'group', 'label' => 'A <group>', 'renderables' => [
                        ['type' => 'Text', 'identifier' => 'nested', 'label' => 'Nested'],
                        ['type' => 'Hidden', 'identifier' => 'hidden', 'label' => 'Hidden', 'defaultValue' => 'h'],
                        ['type' => 'Password', 'identifier' => 'password', 'label' => 'Password'],
                    ]],
                ]],
            ],
        ], $options);
        return [
            "INSERT INTO form_definition (uid, pid, label, identifier, configuration) VALUES (1, 0, 'Contact', 'contact', '" . str_replace("'", "''", json_encode($form, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE)) . "')",
            self::place('1', 'uid IN (10, 11)', $sheets),
        ];
    }

    private const VALUES = [
        'name' => 'Ada Lovelace', 'email' => 'ada@example.com', 'message' => "Line 1\r\nLine 2 & more", 'kind' => 'p',
        'colors' => ['r', 'g'], 'day' => '2025-03-04', 'accept' => '1', 'nested' => 'Inside', 'hidden' => 'h', 'password' => 'secret',
    ];

    /**
     * Shows and submits a form with finishers.
     */
    private static function submission(array $finishers, array $values = [], array $options = [], array $sheets = [], array $typoScript = [], array $configuration = []): array
    {
        return [
            [self::show(), self::send('contact', $values + self::VALUES, 1), self::show()],
            $configuration,
            $typoScript,
            self::form($finishers, $options, $sheets),
        ];
    }

    private static function finisher(string $identifier, array $options = []): array
    {
        return ['identifier' => $identifier] + ($options === [] ? [] : ['options' => $options]);
    }

    private static function upload(array $files, array $values = [], int $page = 1, string $form = 'uploads'): array
    {
        $fields = [];
        foreach ($files as $name => $file) {
            [$source, $client] = is_array($file) ? $file : [$file, $file];
            $field = self::NAMESPACE . '[' . $form . '-10][' . (str_contains($name, '#') ? strstr($name, '#', true) . '][' . substr(strstr($name, '#'), 1) : $name) . ']';
            $fields[$field] = ['source' => self::FILES . $source, 'name' => $client] + (is_array($file) && isset($file[2]) ? ['error' => $file[2]] : []);
        }
        return self::send($form, $values, $page, ['uploadedFiles' => $fields]);
    }

    /**
     * What a form sends again for the files it has.
     */
    private static function submitted(string $element, int $count = 1, array $deleted = []): array
    {
        $name = self::NAMESPACE . '[uploads-10][' . $element . ']';
        $files = [];
        foreach (range(0, $count - 1) as $index) {
            $files[$index] = ['submittedFile' => ['resourcePointer' => '{shownField:' . $name . '[__submittedFiles][' . $index . '][submittedFile][resourcePointer]}']];
        }
        $values = ['__submittedFiles' => $files];
        foreach ($deleted as $index) {
            $values['__deleteFile'][$index] = '{shownField:' . $name . '[__deleteFile][' . $index . ']}';
        }
        return [$element => $values];
    }

    private static function uploadScenarios(): \Generator
    {
        $place = [self::place('uploads')];
        $summary = self::send('uploads', ['text' => 'x'], 2);
        yield 'one file' => [
            [self::show(), self::upload(['document' => 'text.txt']), $summary, self::send('uploads', [], 1), self::send('uploads', [], 0), self::upload([], self::submitted('document')), $summary, self::send('uploads', [], 3)],
            [],
            [],
            $place,
        ];
        yield 'files with an error on the page' => [
            [self::show(), self::upload(['document' => 'text.txt', 'image' => 'pixel.png'], ['note' => 'too long for it']), self::upload([], self::submitted('document') + self::submitted('image') + ['note' => 'ok']), $summary],
            [],
            [],
            $place,
        ];
        yield 'another file instead' => [
            [self::show(), self::upload(['document' => 'text.txt'], ['note' => 'too long for it']), self::upload(['document' => ['other.txt', 'other.txt']], self::submitted('document') + ['note' => 'ok']), $summary],
            [],
            [],
            $place,
        ];
        yield 'an image' => [[self::show(), self::upload(['image' => 'pixel.png']), $summary, self::send('uploads', [], 1), self::send('uploads', [], 0)], [], [], $place];
        yield 'several files' => [
            [
                self::show(),
                self::upload(['many#0' => 'text.txt', 'many#1' => 'other.txt']),
                $summary,
                self::send('uploads', [], 1),
                self::send('uploads', [], 0),
                self::upload(['many#0' => ['text.txt', 'third.txt']], self::submitted('many', 2, [0])),
                $summary,
            ],
            [],
            [],
            $place,
        ];
        yield 'one of several files again' => [
            [self::show(), self::upload(['many#0' => 'text.txt'], ['note' => 'too long for it']), self::upload([], self::submitted('many') + ['note' => 'ok']), $summary],
            [],
            [],
            $place,
        ];
        yield 'files of two visitors' => [
            [
                self::show('/form', ['browser' => 'a']),
                ['browser' => 'a'] + self::upload(['document' => 'text.txt']),
                self::show('/form', ['browser' => 'b']),
                ['browser' => 'b'] + self::upload(['document' => 'text.txt']),
            ],
            [],
            [],
            $place,
        ];
        yield 'a file that is gone from the disk' => [
            [
                self::show(),
                self::upload(['document' => 'text.txt'], ['note' => 'too long for it']),
                ['sql' => ["UPDATE sys_file SET identifier = '/user_upload/gone.txt' WHERE name = 'text.txt'"]] + self::upload([], self::submitted('document') + ['note' => 'ok']),
                $summary,
            ],
            [],
            [],
            $place,
        ];
        yield 'files are removed' => [
            [self::show(), self::upload(['removable' => 'text.txt'], ['note' => 'too long for it']), self::upload([], self::submitted('removable', 1, [0]) + ['note' => 'ok']), $summary],
            [],
            [],
            $place,
        ];
        yield 'removal of a file that may not be removed' => [
            [
                self::show(),
                self::upload(['document' => 'text.txt', 'removable' => 'other.txt'], ['note' => 'too long for it']),
                self::upload([], ['document' => ['__deleteFile' => ['{shownField:' . self::NAMESPACE . '[uploads-10][removable][__deleteFile][0]}']] + self::submitted('document')['document'], 'note' => 'ok']),
                $summary,
            ],
            [],
            [],
            $place,
        ];
        foreach ([
            'text as PDF' => ['document' => ['text.txt', 'text.pdf']],
            'PDF as text' => ['document' => ['tiny.pdf', 'text.txt']],
            'an image as document' => ['document' => 'pixel.png'],
            'PHP' => ['document' => ['text.txt', 'shell.php']],
            'PHP with another extension' => ['document' => ['text.txt', 'shell.php.txt']],
            'PHAR' => ['document' => ['text.txt', 'a.phar']],
            'a path as name' => ['document' => ['text.txt', '../../../evil.txt']],
            'a hidden file' => ['document' => ['text.txt', '.htaccess']],
            'umlauts and blanks' => ['document' => ['text.txt', 'Ä ö & "ü" <b>.txt']],
            'markup in the name' => ['document' => ['text.txt', '"><script>alert(1)</script>.txt']],
            'a file without extension' => ['document' => ['text.txt', 'text']],
            'an empty file' => ['document' => ['empty.txt', 'empty.txt']],
            'no list of types' => ['any' => 'text.txt'],
            'a file too large' => ['limited' => 'large.txt'],
            'a file too small' => ['limited' => 'empty.txt'],
            'a file of the right size' => ['limited' => 'text.txt'],
            'an SVG with a script' => ['drawing' => 'script.svg'],
            'a file that is counted' => ['counted#0' => 'text.txt'],
            'one wrong of several' => ['many#0' => 'text.txt', 'many#1' => 'pixel.png'],
            'a file for a text' => ['note' => 'text.txt'],
            'a list for one file' => ['document#0' => 'text.txt'],
            'one file for a list' => ['many' => 'text.txt'],
        ] as $name => $files) {
            yield 'upload of ' . $name => [[self::show(), self::upload($files), $summary], [], [], $place];
        }
        foreach ([1, 2, 3, 4, 6, 7, 8] as $error) {
            yield 'upload with the error ' . $error => [[self::show(), self::upload(['document' => ['text.txt', 'text.txt', $error]])], [], [], $place];
        }
        yield 'types without restriction' => [
            [self::show(), self::upload(['any' => 'text.txt']), $summary],
            ['SYS' => ['features' => ['security.form.allowUnrestrictedFileUploadMimeTypes' => true]]],
            [],
            $place,
        ];
        yield 'a new folder' => [[self::show(), self::upload(['elsewhere' => 'text.txt']), $summary], [], [], $place];
        $pointer = static fn(string $text, ?string $scope = null): string => $text . hash_hmac('sha1', $text, self::KEY . ($scope ?? 'TYPO3\\CMS\\Form\\Security\\HashScope::resourcePointer'));
        $of = static fn(mixed $value): array => ['document' => ['__submittedFiles' => [['submittedFile' => ['resourcePointer' => $value]]]]];
        foreach ([
            'a pointer without signature' => $of('file:1'),
            'a pointer with a wrong signature' => $of('file:1' . str_repeat('0', 40)),
            'a pointer with another scope' => $of($pointer('file:1', 'TYPO3\\CMS\\Form\\Security\\HashScope::__deleteFile')),
            'a pointer to a missing file' => $of($pointer('file:4711')),
            'a pointer as list' => $of(['a']),
            'a signed pointer to a file of the editors' => $of($pointer('file:1')),
            'file information as text' => ['document' => ['name' => 'a.txt', 'tmp_name' => '/etc/passwd', 'error' => '0', 'size' => '3']],
            'file information without error' => ['document' => ['name' => 'a.txt', 'tmp_name' => '/etc/passwd']],
            'a text instead of a file' => ['document' => '/etc/passwd'],
            'submitted files as text' => ['document' => ['__submittedFiles' => 'abc']],
            'a deletion without signature' => ['removable' => ['__deleteFile' => ['{"property":"removable","fileIndex":0,"fileUid":1}']]],
            'a deletion as list' => ['removable' => ['__deleteFile' => [['a']]]],
        ] as $name => $values) {
            yield $name => [
                [self::show(), self::send('uploads', $values, 1), $summary],
                [],
                [],
                [...$place, "INSERT INTO sys_file (uid, pid, storage, type, identifier, identifier_hash, folder_hash, extension, mime_type, name, sha1, size) VALUES (1, 0, 1, 5, '/readme.txt', '" . sha1('/readme.txt') . "', '" . sha1('/') . "', 'txt', 'text/plain', 'readme.txt', '" . sha1('Read me') . "', 7)"],
            ];
        }
        $lost = static fn(string $name, array $step): array => ['sql' => ["DELETE FROM sys_file WHERE name = '" . $name . "'"]] + $step;
        $form = 'required-upload';
        $files = self::upload(['document' => 'text.txt', 'optional#0' => 'other.txt', 'optional#1' => ['text.txt', 'third.txt']], [], 1, $form);
        $end = self::send($form, [], 3);
        yield 'a required file is gone on the next page' => [
            [self::show(), $files, $lost('text.txt', self::send($form, ['text' => 'x'], 2)), self::upload(['document' => 'other.txt'], [], 1, $form), self::send($form, ['text' => 'x'], 2), $end],
            [],
            [],
            [self::place($form)],
        ];
        yield 'a required file is gone at the end' => [
            [self::show(), $files, self::send($form, ['text' => 'x'], 2), $lost('text.txt', $end)],
            [],
            [],
            [self::place($form)],
        ];
        yield 'a required file is gone on the way back' => [
            [self::show(), $files, self::send($form, ['text' => 'x'], 2), $lost('text.txt', self::send($form, [], 1)), self::send($form, ['text' => ''], 2)],
            [],
            [],
            [self::place($form)],
        ];
        yield 'a required file is gone and replaced' => [
            [self::show(), $files, self::send($form, [], 0), $lost('text.txt', self::upload(['document' => 'other.txt'], [], 1, $form))],
            [],
            [],
            [self::place($form)],
        ];
        yield 'an optional file is gone' => [
            [self::show(), $files, $lost('other.txt', self::send($form, ['text' => 'x'], 2)), $end],
            [],
            [],
            [self::place($form)],
        ];
        yield 'a file that is gone before the end' => [
            [self::show(), self::upload(['document' => 'text.txt', 'required' => 'other.txt']), ['sql' => ["DELETE FROM sys_file WHERE name IN ('text.txt', 'other.txt')"]] + $summary, self::send('uploads', [], 3)],
            [],
            [],
            $place,
        ];
    }

    private static function confirmationScenarios(): \Generator
    {
        yield 'confirmation without options' => self::submission([self::finisher('Confirmation')]);
        yield 'confirmation with values' => self::submission([self::finisher('Confirmation', ['message' => 'Thank you {name}, {kind} with {colors} on {day}: {message}, {nested} {unknown}'])], ['name' => '<script>alert(1)</script><b>A</b>']);
        yield 'confirmation with a rich text' => self::submission([self::finisher('Confirmation', ['message' => '<p>Thank <b>you</b> <a href="https://example.com" onclick="x()">{name}</a></p><script>x()</script>'])]);
        yield 'confirmation of a content element' => self::submission([self::finisher('Confirmation', ['contentElementUid' => 20])]);
        yield 'confirmation of a hidden content element' => self::submission([self::finisher('Confirmation', ['contentElementUid' => '21', 'message' => 'Not shown'])]);
        yield 'confirmation of a content element of a value' => self::submission([self::finisher('Confirmation', ['contentElementUid' => '{name}'])], ['name' => '20']);
        yield 'confirmation with another object' => self::submission([self::finisher('Confirmation', ['contentElementUid' => 20, 'typoscriptObjectPath' => 'lib.other'])], [], [], [], ['lib.other = TEXT', 'lib.other.current = 1', 'lib.other.wrap = <em>|</em>']);
        yield 'confirmation with an unknown object' => self::submission([self::finisher('Confirmation', ['contentElementUid' => 20, 'typoscriptObjectPath' => 'lib.nothing.here'])]);
        yield 'confirmation with variables' => self::submission([self::finisher('Confirmation', [
            'templateName' => 'Thanks', 'variables' => ['extra' => 'An <extra>', 'form' => 'not replaced'],
            'templateRootPaths' => [20 => 'EXT:rust_oracle_formfrontend/Resources/Private/Templates/'],
        ])]);
        yield 'confirmation without template' => self::submission([self::finisher('Confirmation', ['templateName' => 7])]);
        yield 'two confirmations' => self::submission([self::finisher('Confirmation', ['message' => 'One']), self::finisher('Confirmation', ['message' => '0']), self::finisher('Confirmation', ['message' => 'Three'])]);
        yield 'disabled finisher' => self::submission([self::finisher('Confirmation', ['message' => 'One', 'renderingOptions' => ['enabled' => false]]), self::finisher('Confirmation', ['message' => 'Two', 'renderingOptions' => ['enabled' => '{accept}']]), self::finisher('Confirmation', ['message' => 'Three', 'renderingOptions' => ['enabled' => '{hidden}']])], ['hidden' => '0']);
        yield 'an error ends the finishers' => self::submission([self::finisher('Confirmation', ['message' => 'One']), self::finisher('Confirmation', ['templateName' => 7]), self::finisher('Confirmation', ['message' => 'Three'])]);
        yield 'an error with its own message' => self::submission([self::finisher('Confirmation', ['templateName' => 7, 'errorMessage' => 'Sorry, <b>{name}</b>'])]);
        yield 'unknown finisher' => self::submission([self::finisher('Nothing')]);
        yield 'closure without function' => self::submission([self::finisher('Closure'), self::finisher('Confirmation')]);
        yield 'closure as text' => self::submission([self::finisher('Closure', ['closure' => 'phpinfo'])]);
        yield 'finishers with labels' => [
            [self::show(), self::send('labels', ['by-form' => 'x', 'by-element' => 'four', 'options' => 'a'], 1), self::send('labels', [], 2)],
            [],
            ['plugin.tx_form.settings.formDefinitionOverrides.labels.finishers.0.identifier = Confirmation', 'plugin.tx_form.settings.formDefinitionOverrides.labels.finishers.0.options.message = Not translated {options}'],
            [self::place('labels')],
        ];
    }

    private static function redirectScenarios(): \Generator
    {
        $redirect = static fn(array $options): array => [self::finisher('Confirmation', ['message' => 'Lost']), self::finisher('Redirect', $options), self::finisher('SaveToDatabase', ['table' => 'tx_rustoracleformfrontend_plain', 'databaseColumnMappings' => ['name' => ['value' => 'too late']]])];
        yield 'redirect' => self::submission($redirect(['pageUid' => 4]));
        yield 'redirect without options' => self::submission($redirect([]));
        yield 'redirect with all options' => self::submission($redirect(['pageUid' => 'pages_4', 'additionalParameters' => '&a=1&b={name}', 'fragment' => 'c20', 'statusCode' => 301]));
        yield 'redirect with hostile values' => self::submission(
            $redirect(['pageUid' => 4, 'additionalParameters' => 'name={name}', 'fragment' => '{message}']),
            ['name' => "x&id=1&y=\r\nLocation: https://evil.example/", 'message' => "a\r\nSet-Cookie: x=y"],
        );
        yield 'redirect to a value' => self::submission($redirect(['pageUid' => '{name}']), ['name' => 'https://evil.example/']);
        yield 'redirect to an unknown page' => self::submission($redirect(['pageUid' => 4711]));
        yield 'redirect in German' => [[self::show('/de/formular'), self::send('contact', self::VALUES, 1)], [], [], self::form($redirect(['pageUid' => 1]))];
    }

    private static function flashMessageScenarios(): \Generator
    {
        yield 'flash message' => self::submission([self::finisher('FlashMessage', ['messageBody' => 'Thank you, {kind} {name}', 'messageTitle' => 'Title {day}', 'messageCode' => 5])], ['name' => '<b>x</b>']);
        yield 'flash message without code' => self::submission([self::finisher('FlashMessage', ['messageBody' => 'Thank you'])]);
        yield 'flash message without body' => self::submission([self::finisher('FlashMessage', ['messageCode' => 5])]);
        yield 'flash message with arguments' => self::submission([self::finisher('FlashMessage', ['messageBody' => 'A %s and %d', 'messageArguments' => ['{name}', 7], 'messageCode' => 5])], ['name' => '100%s']);
        foreach ([-2, -1, 1, 2, 3, 'x', '2'] as $severity) {
            yield 'flash message of severity ' . json_encode($severity) => self::submission([self::finisher('FlashMessage', ['messageBody' => 'Body', 'messageCode' => 5, 'severity' => $severity])]);
        }
    }

    protected static function databaseScenarios(): \Generator
    {
        $table = 'tx_rustoracleformfrontend_submission';
        $elements = [
            'name' => ['mapOnDatabaseColumn' => 'name'], 'message' => ['mapOnDatabaseColumn' => 'message', 'skipIfValueIsEmpty' => true],
            'colors' => ['mapOnDatabaseColumn' => 'colors'], 'day' => ['mapOnDatabaseColumn' => 'day'], 'accept' => ['mapOnDatabaseColumn' => 'accepted'],
            'nested' => ['mapOnDatabaseColumn' => 'nested'], 'unknown' => ['mapOnDatabaseColumn' => 'nothing'], 'kind' => ['skipIfValueIsEmpty' => true],
        ];
        $mappings = ['pid' => ['value' => 20], 'amount' => ['value' => '{hidden}'], 'nested' => ['value' => '', 'skipIfValueIsEmpty' => true]];
        $save = static fn(array $options): array => [self::finisher('SaveToDatabase', $options + ['table' => $table]), self::finisher('Confirmation', ['message' => 'Row {SaveToDatabase.insertedUids.0} {SaveToDatabase.insertedUids.1}'])];
        yield 'row of the values' => self::submission($save(['elements' => $elements, 'databaseColumnMappings' => $mappings]), ['hidden' => '12.5']);
        yield 'row of empty values' => self::submission($save(['elements' => $elements, 'databaseColumnMappings' => $mappings]), ['name' => '', 'message' => '', 'colors' => [''], 'day' => '', 'accept' => '', 'nested' => '', 'hidden' => '0']);
        yield 'row of hostile values' => self::submission(
            $save(['elements' => $elements, 'databaseColumnMappings' => $mappings + ['password' => ['value' => "{name}') --"]]]),
            ['name' => "'; DROP TABLE tx_rustoracleformfrontend_submission; --", 'message' => '" OR 1=1 \\', 'colors' => ["x','y"], 'nested' => ':name ? {password}', 'hidden' => '1'],
        );
        yield 'row of a text for a number' => self::submission($save(['elements' => $elements, 'databaseColumnMappings' => $mappings]), ['hidden' => "1' OR 1"]);
        yield 'row of lists for texts' => self::submission($save(['elements' => $elements]), ['name' => ['a', 'b'], 'nested' => ['x' => ['y' => 'z']]]);
        yield 'row with a format of the date' => self::submission($save(['elements' => ['day' => ['mapOnDatabaseColumn' => 'name', 'dateFormat' => 'D, d.m.Y']]]));
        yield 'row of the first part of a name' => self::submission(
            $save(['elements' => ['sub' => ['mapOnDatabaseColumn' => 'name'], 'name' => ['mapOnDatabaseColumn' => 'nested']]]),
            ['sub' => ['part' => 'x']],
            ['renderables' => [0 => ['renderables' => [8 => ['type' => 'Text', 'identifier' => 'sub.part', 'label' => 'Part']]]]],
        );
        yield 'row with a hashed password' => self::submission($save(['elements' => ['password' => ['mapOnDatabaseColumn' => 'password', 'hashed' => true], 'name' => ['mapOnDatabaseColumn' => 'name', 'hashed' => '1']]]));
        yield 'row with given times' => self::submission($save(['databaseColumnMappings' => ['crdate' => ['value' => 5], 'tstamp' => ['value' => '{__currentTimestamp}'], 'message' => ['value' => '', 'skipIfValueIsEmpty' => true], 'colors' => ['value' => ''], 'name' => ['value' => 'x']]]));
        // On PostgreSQL the uid is one that anything else in the session got before.
        yield 'row of a table without TCA' => self::submission([self::finisher('SaveToDatabase', ['table' => 'tx_rustoracleformfrontend_plain', 'elements' => ['name' => ['mapOnDatabaseColumn' => 'name'], 'nested' => ['mapOnDatabaseColumn' => 'value']]]), self::finisher('Confirmation', ['message' => 'Row saved'])]);
        yield 'several rows' => self::submission([
            self::finisher('SaveToDatabase', [
                ['table' => $table, 'elements' => ['name' => ['mapOnDatabaseColumn' => 'name']]],
                ['table' => 'tx_rustoracleformfrontend_plain', 'databaseColumnMappings' => ['name' => ['value' => 'child'], 'value' => ['value' => '{SaveToDatabase.insertedUids.0}']]],
                ['table' => $table, 'mode' => 'update', 'whereClause' => ['uid' => '{SaveToDatabase.insertedUids.0}'], 'databaseColumnMappings' => ['nested' => ['value' => 'updated']]],
            ]),
            self::finisher('Confirmation', ['message' => 'Row {SaveToDatabase.insertedUids.0}, {SaveToDatabase.insertedUids.1}, {SaveToDatabase.insertedUids.2}']),
        ]);
        $rows = ["INSERT INTO $table (uid, pid, name, nested, crdate, tstamp) VALUES (7, 20, 'Ada Lovelace', 'before', 1, 1), (8, 20, 'Other', 'before', 1, 1)"];
        $update = static function (array $where, array $values = []) use ($save, $rows): array {
            $scenario = self::submission($save(['mode' => 'update', 'whereClause' => $where, 'databaseColumnMappings' => ['nested' => ['value' => 'after']]]), $values);
            $scenario[3] = [...$scenario[3], ...$rows];
            return $scenario;
        };
        yield 'update of a row' => $update(['name' => '{name}']);
        yield 'update with a hostile condition' => $update(['name' => '{name}'], ['name' => "x' OR '1'='1"]);
        yield 'update with several conditions' => $update(['name' => '{name}', 'uid' => 8]);
        yield 'update without condition' => $update([]);
        yield 'unknown table' => self::submission($save(['table' => 'tx_nothing', 'databaseColumnMappings' => ['name' => ['value' => 'x']]]));
        yield 'unknown column' => self::submission($save(['databaseColumnMappings' => ['nothing' => ['value' => 'x']]]));
        yield 'nothing to save' => self::submission($save(['table' => 'tx_rustoracleformfrontend_plain']));
    }

    private static function mailScenarios(): \Generator
    {
        $options = ['subject' => 'Message of {name}', 'recipients' => ['editor@example.com' => 'The "Editor" & Co'], 'senderAddress' => 'site@example.com', 'senderName' => 'Site {kind}'];
        $mail = static fn(array $more = [], array $values = [], string $identifier = 'EmailToReceiver', array $form = []): array => self::submission([self::finisher($identifier, $more + $options), self::finisher('Confirmation', ['message' => 'Sent'])], $values, $form);
        yield 'mail to the editor' => $mail();
        yield 'mail to the visitor' => $mail(['recipients' => ['{email}' => '{name}'], 'message' => 'Thanks {name}'], [], 'EmailToSender');
        yield 'mail as text only' => $mail(['addHtmlPart' => false]);
        yield 'mail as text only by a text' => $mail(['addHtmlPart' => '0']);
        yield 'mail with a message' => $mail(['title' => 'Title of {name}', 'message' => "<p>Dear {name},</p>\n<p>your <b>message</b>:</p> {formValues} <p>Bye <a href=\"https://example.com/?a=1&amp;b=2\">there</a></p>"]);
        yield 'mail with a message only' => $mail(['message' => '<p>No values, {kind}</p>']);
        yield 'mail with all recipients' => $mail([
            'recipients' => ['a@example.com' => 'A', 'b@example.com' => ''], 'replyToRecipients' => ['{email}' => '{name}'],
            'carbonCopyRecipients' => ['c@example.com' => 'Jürgen Ö'], 'blindCarbonCopyRecipients' => ['d@example.com' => 'Secret'],
        ]);
        yield 'mail with a list of recipients' => $mail(['recipients' => ['a@example.com', ['b@example.com', 'B'], ' c@example.com ', 'not an address', ['']]]);
        yield 'mail with hostile values' => $mail(
            ['recipients' => ['{email}' => '{name}'], 'replyToRecipients' => ['{nested}' => '{message}'], 'senderName' => '{name}', 'title' => '{message}', 'message' => '{message} {formValues}'],
            ['name' => "Eve\r\nBcc: victim@example.com", 'email' => 'eve@example.com', 'message' => "<script>alert(1)</script><img src=x onerror=alert(1)>\r\n.\r\nSubject: x", 'nested' => "eve@example.com\r\nCc: victim@example.com"],
        );
        yield 'mail to several addresses of a value' => $mail(['recipients' => ['{email}' => '']], ['email' => 'a@example.com, b@example.com']);
        yield 'mail to addresses of a list' => $mail(['recipients' => ['{colors}' => 'x']]);
        yield 'mail without subject' => $mail(['subject' => '{name}'], ['name' => '']);
        yield 'mail without recipients' => $mail(['recipients' => ['{email}' => '']], ['email' => 'nobody']);
        yield 'mail without sender' => $mail(['senderAddress' => '']);
        yield 'mail with an invalid sender' => $mail(['senderAddress' => '{email}'], ['email' => 'nobody']);
        yield 'mail without template' => $mail(['templateName' => '']);
        yield 'mail with the old template' => $mail(['templateName' => '{@format}.html']);
        yield 'mail with an own template' => $mail(['templateName' => 'Mail', 'templateRootPaths' => [20 => 'EXT:rust_oracle_formfrontend/Resources/Private/Templates/'], 'variables' => ['extra' => 'An <extra>']]);
        foreach (['record', 'modify'] as $mode) {
            $scenario = $mail();
            $scenario[1] = ['EXTCONF' => ['rust_oracle_formfrontend' => $mode]];
            yield 'mail with a listener: ' . $mode => $scenario;
        }
        $variants = [2 => ['variants' => [['identifier' => 'not-in-mails', 'condition' => 'finisherIdentifier == "EmailToReceiver"', 'renderingOptions' => ['enabled' => false]]]]];
        yield 'mail without an element' => $mail([], ['message' => 'Only for the page'], 'EmailToReceiver', ['renderables' => [0 => ['renderables' => $variants]]]);
        yield 'mail in German' => $mail(['translation' => ['language' => 'de']], [], 'EmailToReceiver', ['renderables' => [0 => ['renderables' => [0 => ['renderingOptions' => ['translation' => ['translationFiles' => ['EXT:rust_oracle_formfrontend/Resources/Private/Language/forms.xlf']]]]]]]]);
        yield 'mail with a long subject' => $mail(['subject' => str_repeat('Ein längerer Betreff mit Umlauten äöü ', 5)]);
        yield 'mail that cannot be sent' => self::submission(
            [self::finisher('EmailToReceiver', $options), self::finisher('Confirmation')],
            [],
            [],
            [],
            [],
            ['MAIL' => ['transport' => 'smtp', 'transport_smtp_server' => '127.0.0.1:1']],
        );
        $finishers = [
            'plugin.tx_form.settings.formDefinitionOverrides.uploads.finishers {',
            '  0.identifier = EmailToReceiver',
            '  0.options.subject = With files',
            '  0.options.recipients.editor@example\\.com = Editor',
            '  0.options.senderAddress = site@example.com',
            '  1.identifier = SaveToDatabase',
            '  1.options.table = tx_rustoracleformfrontend_submission',
            '  1.options.elements.document.mapOnDatabaseColumn = name',
            '  1.options.elements.many.mapOnDatabaseColumn = message',
            '  1.options.elements.image.mapOnDatabaseColumn = nested',
            '  1.options.elements.image.saveFileIdentifierInsteadOfUid = 1',
        ];
        $steps = [
            self::show(),
            self::upload(['document' => ['text.txt', 'Bericht äöü "1" & ein ziemlich langer Name, der nicht in eine Zeile passt.txt'], 'image' => 'pixel.png', 'many#0' => 'text.txt', 'many#1' => ['large.txt', 'other.txt']]),
            self::send('uploads', ['text' => 'x'], 2),
            self::send('uploads', [], 3),
        ];
        yield 'mail with files' => [$steps, [], [...$finishers, '}'], [self::place('uploads')]];
        $file = [8 => ['type' => 'FileUpload', 'identifier' => 'file', 'label' => 'File', 'properties' => ['allowedMimeTypes' => ['text/plain']]]];
        yield 'mail without files' => [
            [self::show(), self::upload(['file' => 'text.txt'], self::VALUES, 1, 'contact')],
            [],
            [],
            self::form([self::finisher('EmailToReceiver', ['attachUploads' => false] + $options), self::finisher('Confirmation', ['message' => 'Sent'])], ['renderables' => [0 => ['renderables' => $file]]]),
        ];
        yield 'files are deleted at the end' => [$steps, [], [...$finishers, '  0.options.attachUploads = 0', '  2.identifier = DeleteUploads', '  3.identifier = Confirmation', '}'], [self::place('uploads')]];
    }

    /**
     * Values that look like placeholders.
     */
    private static function placeholderScenarios(): \Generator
    {
        $message = static fn(string $text, array $values): array => self::submission([self::finisher('Confirmation', ['message' => $text])], $values);
        yield 'value that is a placeholder' => $message('Hello {name}', ['name' => '{email}']);
        yield 'only a value that is a placeholder' => $message('{name}', ['name' => '{email}']);
        yield 'value that is a placeholder of the form' => $message('Hello {name}', ['name' => '{formDefinition.persistenceIdentifier}']);
        yield 'value that is a placeholder of an object' => $message('Hello {name}', ['name' => '{formDefinition}']);
        yield 'value that is a placeholder of a path' => $message('Hello {name}', ['name' => '{formDefinition.renderingOptions.templateRootPaths}']);
        yield 'value with braces' => $message('{name}{message}', ['name' => '{}{{a}', 'message' => '{']);
        yield 'placeholders of the state' => $message('{formState.formValues.kind} {formState.formValues.colors} {formValues.kind} {formState.lastDisplayedPageIndex} {day} {identifier} {__currentTimestampx}', []);
        yield 'list in a text' => $message('{colors}, {colors}', ['colors' => ['r', 'unknown']]);
        yield 'list with a list in a text' => $message('{colors}, {colors}', ['colors' => ['r', ['nested' => 'x']]]);
        yield 'list as text' => $message('{colors}', []);
        yield 'date as text' => $message('{day}', []);
        yield 'date without value' => $message('{day}|{accept}', ['day' => '', 'accept' => '']);
    }

    private static function flexFormScenarios(): \Generator
    {
        $sheet = static fn(string $finisher): string => md5('1' . 'standard' . 'contact' . $finisher);
        $field = 'settings.finishers.';
        $sheets = [
            $sheet('Confirmation') => [$field . 'Confirmation.message' => 'From the <b>editor</b> for {name}', $field . 'Confirmation.contentElementUid' => ''],
            $sheet('EmailToReceiver') => [
                $field . 'EmailToReceiver.subject' => 'Subject of the editor',
                $field . 'EmailToReceiver.recipients' => ['<el index="el"><section index="a"><itemType index="_arrayContainer"><el>'
                    . '<field index="email"><value index="vDEF">other@example.com</value></field><field index="name"><value index="vDEF">Other</value></field>'
                    . '</el></itemType><itemType index="_TOGGLE">0</itemType></section></el>'],
                $field . 'EmailToReceiver.addHtmlPart' => '0',
            ],
        ];
        $finishers = [
            self::finisher('EmailToReceiver', ['subject' => 'Subject of the form', 'recipients' => ['editor@example.com' => 'Editor'], 'senderAddress' => 'site@example.com']),
            self::finisher('Confirmation', ['message' => 'From the form']),
        ];
        foreach (['1', '0'] as $override) {
            $of = ['sDEF' => ['settings.persistenceIdentifier' => '1', 'settings.overrideFinishers' => $override]] + $sheets;
            yield 'options of the content element: ' . $override => self::submission($finishers, [], ['renderingOptions' => ['translation' => ['translationFiles' => [20 => 'EXT:rust_oracle_formfrontend/Resources/Private/Language/forms.xlf']]]], $of);
        }
    }
}
