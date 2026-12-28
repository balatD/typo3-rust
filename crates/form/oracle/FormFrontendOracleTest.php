<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use Psr\Http\Message\ResponseInterface;
use Psr\Http\Message\ServerRequestInterface;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Frontend\Http\Application;
use TYPO3\CMS\RustOracle\Extbase\ExtbaseRecording;

require_once __DIR__ . '/../../frontend/oracle/FrontendLoginOracleTest.php';
require_once __DIR__ . '/../../extbase/oracle/ExtbaseRecording.php';
require_once __DIR__ . '/Extensions/rust_oracle_formfrontend/Classes/EventListener/PageCacheIdentifier.php';
require_once __DIR__ . '/Extensions/rust_oracle_formfrontend/Classes/EventListener/EventRecorder.php';

/**
 * Records forms on pages: all elements, pages back and forth, validation, variants, labels and
 * manipulated requests.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/form/oracle/FormFrontendOracleTest.php
 */
class FormFrontendOracleTest extends FrontendLoginOracleTest
{
    use ExtbaseRecording;

    protected const FIXTURE = '../../../form/tests/fixtures/frontend.json';

    protected const KEY = '1234123412341234123412341234123412341234123412341234123412341234';
    protected const NAMESPACE = 'tx_form_formframework';
    protected const FORMS = 'EXT:rust_oracle_formfrontend/Resources/Private/Forms/';

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'form'];

    protected array $testExtensionsToLoad = ['crates/form/oracle/Extensions/rust_oracle_formfrontend'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'encryptionKey' => self::KEY,
            'sitename' => 'Oracle & Söhne',
            'caching' => [
                'cacheConfigurations' => [
                    'pages' => ['backend' => \TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend::class],
                ],
            ],
        ],
    ];

    protected function setUp(): void
    {
        $this->configurationToUseInTestInstance['RTE']['Presets']['form-oracle'] = 'EXT:rust_oracle_formfrontend/Configuration/RTE/Oracle.yaml';
        parent::setUp();
    }

    protected function importFixtures(): void
    {
        $this->importCSVDataSet(__DIR__ . '/Fixtures/frontend.csv');
    }

    /**
     * The tests run on the command line, where flash messages render as plain text.
     */
    protected function handle(Application $application, ServerRequestInterface $request): ResponseInterface
    {
        $initialize = static fn(bool $cli) => Environment::initialize(
            Environment::getContext(),
            $cli,
            Environment::isComposerMode(),
            Environment::getProjectPath(),
            Environment::getPublicPath(),
            Environment::getVarPath(),
            Environment::getConfigPath(),
            Environment::getCurrentScript(),
            Environment::isWindows() ? 'WINDOWS' : 'UNIX',
        );
        $initialize(false);
        // Broken forms and requests read options and values that are not there.
        set_error_handler(static fn(): bool => true, E_WARNING | E_USER_DEPRECATED | E_DEPRECATED);
        try {
            return parent::handle($application, $request);
        } finally {
            restore_error_handler();
            $initialize(true);
        }
    }

    protected function observedTables(): array
    {
        $rows = fn(string $query): array => $this->connection()->executeQuery($query)->fetchAllAssociative();
        return parent::observedTables() + [
            'events' => $rows('SELECT * FROM tx_rustoracleformfrontend_event ORDER BY uid'),
        ];
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['confVars']['EXTENSIONS'] = $GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS'];
        $environment['confVars']['RTE'] = $GLOBALS['TYPO3_CONF_VARS']['RTE'];
        $environment['confVars']['EXTCONF']['extbase'] = $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['extbase'];
        return $environment + ['persistenceClasses' => self::persistenceClasses($this->get(PackageManager::class))];
    }

    public static function scenarios(): \Generator
    {
        yield from self::elementScenarios();
        yield from self::validationScenarios();
        yield from self::pageScenarios();
        yield from self::variantScenarios();
        yield from self::labelScenarios();
        yield from self::honeypotScenarios();
        yield from self::definitionScenarios();
        yield from self::hostileScenarios();
        yield from self::integrationScenarios();
        yield from self::eventScenarios();
    }

    protected static function flexForm(string $form, array $sheets = []): string
    {
        $xml = '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data>';
        foreach (array_replace(['sDEF' => ['settings.persistenceIdentifier' => $form]], $sheets) as $sheet => $fields) {
            $xml .= '<sheet index="' . $sheet . '"><language index="lDEF">';
            foreach ($fields as $name => $value) {
                $xml .= '<field index="' . $name . '">' . (is_array($value) ? $value[0] : '<value index="vDEF">' . htmlspecialchars((string)$value) . '</value>') . '</field>';
            }
            $xml .= '</language></sheet>';
        }
        return $xml . '</data></T3FlexForms>';
    }

    /**
     * The statement that puts a form into a content element.
     */
    protected static function place(string $form, string $where = 'uid IN (10, 11)', array $sheets = []): string
    {
        $form = preg_match('#:|^/|^\d+$#', $form) ? $form : self::FORMS . $form . '.form.yaml';
        return "UPDATE tt_content SET pi_flexform = '" . str_replace("'", "''", self::flexForm($form, $sheets)) . "' WHERE " . $where;
    }

    protected static function show(string $path = '/form', array $options = []): array
    {
        return self::get_($path, $options);
    }

    /**
     * What the browser sends for the form it shows, with the values of the visitor.
     */
    protected static function send(string $form, array $values = [], int|string|array|null $page = null, array $options = [], int $uid = 10): array
    {
        $name = $form . '-' . $uid;
        $field = static fn(string $path): string => '{shownField:' . self::NAMESPACE . '[' . $name . ']' . $path . '}';
        $body = [
            '__state' => $field('[__state]'),
            '__session' => $field('[__session]'),
            '__trustedProperties' => '{shownField:' . self::NAMESPACE . '[__trustedProperties]}',
        ];
        $internal = ['__currentPage' => $page ?? 1] + array_diff_key($body, ['__trustedProperties' => 1]);
        $internal = array_map(static fn(mixed $value): mixed => is_int($value) ? (string)$value : $value, $internal);
        foreach ($options['internal'] ?? [] as $key => $value) {
            if ($value === null) {
                unset($internal[$key]);
            } else {
                $internal[$key] = $value;
            }
        }
        unset($options['internal']);
        return [
            'method' => $options['method'] ?? 'POST',
            'url' => $options['url'] ?? 'http://website.local{action}',
            'body' => [self::NAMESPACE => [
                $name => $values + $internal,
                '__trustedProperties' => $body['__trustedProperties'],
            ]],
        ] + $options;
    }

    private static function elementScenarios(): \Generator
    {
        $texts = [
            'name' => 'Grace <b>Hopper</b>', 'message' => "First\r\nSecond & third", 'secret' => 'hidden',
            'advanced' => ['password' => 'p4ss', 'confirmation' => 'p4ss'], 'email' => 'grace@example.com',
            'phone' => '+49 123', 'url' => 'https://example.com/?a=1&b=2', 'number' => '4', 'hidden' => 'changed',
        ];
        $choices = [
            'accept' => '1', 'checked' => '', 'colors' => ['green', 'blue'], 'numbers' => ['', '2'], 'size' => 'l',
            'country-list' => 'a', 'chosen' => '10', 'many' => ['x', 'y'], 'country' => 'AT', 'only' => 'FR',
        ];
        $dates = [
            'day' => '2025-03-04', 'empty-day' => '', 'relative-day' => date('Y-m-d', time() + 3 * 86400),
            'picker' => ['date' => '05.06.2025', 'dateFormat' => 'd.m.Y', 'hour' => '09', 'minute' => '07'],
            'plain-picker' => ['date' => '', 'dateFormat' => 'Y-m-d'],
            'filled-picker' => ['date' => '2025-01-02', 'dateFormat' => 'Y-m-d'],
            'in-outer' => 'Outer', 'in-inner' => 'Inner',
        ];
        $grid = ['left' => 'L', 'middle' => 'M', 'right' => 'R'];
        $steps = [
            self::show(),
            self::send('elements', $texts, 1),
            self::send('elements', $choices, 2),
            self::send('elements', $dates, 3),
            self::send('elements', $grid, 4),
        ];
        yield 'all elements' => [[...$steps, self::send('elements', [], 5)], [], [], [self::place('elements')]];
        yield 'all elements and back' => [
            [...$steps, self::send('elements', [], 3), self::send('elements', $grid, 2), self::send('elements', $dates, 1), self::send('elements', $choices, 0)],
            [],
            [],
            [self::place('elements')],
        ];
        yield 'all elements with errors' => [
            [
                self::show(),
                self::send('elements', ['name' => '', 'message' => 'ab', 'advanced' => ['password' => 'a', 'confirmation' => 'b'], 'email' => 'no', 'number' => '9'] + $texts, 1),
                self::send('elements', $texts, 1),
                self::send('elements', ['numbers' => ['1', '2', '3'], 'country-list' => ''] + $choices, 2),
                self::send('elements', $choices, 2),
                self::send('elements', ['day' => '2019-01-01', 'relative-day' => '2020-01-01', 'picker' => ['date' => 'never', 'dateFormat' => 'd.m.Y', 'hour' => '09', 'minute' => '07']] + $dates, 3),
                self::send('elements', ['day' => 'no date', 'relative-day' => '2100-01-01'] + $dates, 3),
            ],
            [],
            [],
            [self::place('elements')],
        ];
        yield 'all elements in XHTML' => [array_slice($steps, 0, 4), [], ['config.doctype = xhtml_strict'], [self::place('elements')]];
        yield 'markup in definitions' => [[self::show(), self::send('markup', ['plain' => '"><script>alert(3)</script>'], 0)], [], [], [self::place('markup')]];
        yield 'markup in definitions of the database' => [
            [self::show()],
            [],
            [],
            ["INSERT INTO form_definition (uid, pid, label, identifier, configuration) VALUES (1, 0, 'Markup', 'stored', '" . str_replace("'", "''", json_encode([
                'type' => 'Form', 'identifier' => 'stored', 'label' => '<i>Stored</i>', 'prototypeName' => 'standard',
                'renderingOptions' => ['honeypot' => ['enable' => false]],
                'renderables' => [['type' => 'Page', 'identifier' => 'page', 'label' => '<b>Page</b>', 'renderables' => [
                    ['type' => 'Checkbox', 'identifier' => 'rich', 'label' => '<p>A <a href="https://example.com" onclick="x()">link</a><img src="x"></p>'],
                    ['type' => 'Text', 'identifier' => 'text', 'label' => '<b>Text</b>', 'defaultValue' => '<i>5</i> < 6'],
                ]]],
            ])) . "')", self::place('1', 'uid = 10')],
        ];
        yield 'identifiers with dots' => [
            [self::show(), self::send('dotted', ['person' => ['name' => '', 'address' => ['city' => 'London']]], 1), self::send('dotted', ['person' => ['name' => 'Grace', 'address' => ['city' => 'London']]], 1), self::send('dotted', [], 0)],
            [],
            [],
            [self::place('dotted')],
        ];
        yield 'own templates' => [[self::show(), self::send('templates', ['text' => 'a', 'nested' => 'b'], 0)], [], [], [self::place('templates')]];
        yield 'two forms' => [
            [self::show('/two'), self::send('pages', ['one' => 'x'], 1, [], 13), self::show('/two')],
            [],
            [],
            [self::place('pages', 'uid IN (12, 13)')],
        ];
        yield 'no form chosen' => [[self::show()]];
    }

    private static function validationScenarios(): \Generator
    {
        $valid = [
            'notempty' => 'a', 'alphanumeric' => 'abc123', 'text' => 'Text', 'length' => 'abcd', 'minlength' => 'abc', 'maxlength' => 'abcde',
            'email' => 'a@example.com', 'integer' => '12', 'float' => '1.5', 'numberfield' => '-7', 'range' => '5', 'regex' => 'ab-12',
            'datetime' => '', 'count' => ['a', 'b'], 'date' => '2024-06-01',
            'password' => ['password' => 'long enough', 'confirmation' => 'long enough'], 'message' => 'abc', 'nested' => 'x',
        ];
        $invalid = [
            'notempty' => '', 'alphanumeric' => 'a b', 'text' => '<b>Text</b>', 'length' => 'ab', 'minlength' => 'ä', 'maxlength' => 'äöüßäö',
            'email' => 'a@', 'integer' => '1.2', 'float' => 'x', 'numberfield' => 'x', 'range' => '11', 'regex' => 'AB',
            'datetime' => 'x', 'count' => ['a'], 'date' => '2025-01-01', 'password' => ['password' => 'a', 'confirmation' => 'b'], 'message' => '', 'nested' => '',
        ];
        $place = [self::place('validators')];
        yield 'valid values' => [[self::show(), self::send('validators', $valid)], [], [], $place];
        yield 'invalid values' => [[self::show(), self::send('validators', $invalid), self::send('validators', $valid)], [], [], $place];
        yield 'invalid values in German' => [[self::show('/de/formular'), self::send('validators', $invalid)], [], [], $place];
        yield 'empty values' => [[self::show(), self::send('validators', array_map(static fn(mixed $value): mixed => is_array($value) ? [''] : '', $valid))], [], [], $place];
        yield 'no values' => [[self::show(), self::send('validators')], [], [], $place];
        $values = [
            'notempty' => ['0', ' ', "\n"], 'alphanumeric' => ['äöü', 'a-b', "a\n", '0'], 'text' => ['a & b', '"a"', '1 < 2'],
            'length' => ['abcdef', 'äöü', 'abc'], 'email' => ['a@b', 'ä@example.com', 'a@exämple.com', "a@example.com\nBcc: b@example.com", ' a@example.com'],
            'integer' => ['-3', '+3', '0x1', '1e3', '012', ' 1'], 'float' => ['1e3', '1,5', '.5', '-1', 'NAN'], 'numberfield' => ['1.5', '1e3', ' 1', '0x1'],
            'range' => ['1', '10', '0', '1.5', 'x', '11.0'], 'regex' => ['a-1', "a-1\n", 'a-'],
            'datetime' => ['2024-01-02', '2024-01-02T03:04:05+00:00', '0'], 'count' => [['a', 'b', 'c'], ['a', 'a'], 'a', ['a' => ['b'], 'c' => 'd']],
            'date' => ['2023-12-31', '2024-01-01', '2024-12-31', '2024-02-30', '2024-01-99', '2024-13-01', '01.02.2024', ['date' => '2024-01-01', 'dateFormat' => 'Y-m-d'], "2024-05-05\n"],
            'password' => [['password' => 'abc', 'confirmation' => 'abc'], ['password' => 'abcd'], ['confirmation' => 'abcd'], ['password' => '', 'confirmation' => ''], ['password' => ['a'], 'confirmation' => ['a']], []],
            'message' => ['a b', "\t"],
        ];
        $steps = [self::show()];
        foreach ($values as $element => $list) {
            foreach ($list as $value) {
                $steps[] = self::send('validators', [$element => $value] + $valid);
                $steps[] = self::show();
            }
        }
        yield 'values at the limits' => [$steps, [], [], $place];
    }

    private static function pageScenarios(): \Generator
    {
        $place = [self::place('pages')];
        $first = self::send('pages', ['one' => 'x'], 1);
        $second = self::send('pages', ['two' => '2', 'list' => ['b']], 2);
        $third = self::send('pages', ['three' => 'y'], 3);
        yield 'forwards' => [[self::show(), $first, $second, $third], [], [], $place];
        yield 'to the end' => [[self::show(), $first, $second, $third, self::send('pages', [], 4)], [], [], $place];
        yield 'back and forth' => [
            [self::show(), $first, self::send('pages', ['two' => 'not a number'], 0), self::send('pages', ['one' => 'changed'], 1), $second, self::send('pages', ['three' => ''], 1), $second, $third],
            [],
            [],
            $place,
        ];
        yield 'an error stays on the page' => [[self::show(), self::send('pages', ['one' => ''], 1), $first, self::send('pages', ['two' => 'x'], 2), $second], [], [], $place];
        yield 'back from the summary with values of another page' => [
            [self::show(), $first, $second, $third, self::send('pages', ['one' => 'injected', 'three' => 'injected'], 2), $third],
            [],
            [],
            $place,
        ];
        foreach (['2', '3', '4', '99', '-1', '0', '', 'abc', '1.0', '01', ' 1', '9223372036854775808', ['1']] as $index => $page) {
            yield 'page ' . $index . ' ' . json_encode($page) . ' after the first' => [[self::show(), self::send('pages', ['one' => 'x'], $page)], [], [], $place];
        }
        yield 'pages in German' => [[self::show('/de/formular'), self::send('pages', ['one' => ''], 1), self::send('pages', ['one' => 'x'], 1)], [], [], $place];
        yield 'after another visitor' => [
            [self::show('/form', ['browser' => 'a']), self::show('/form', ['browser' => 'b']), ['browser' => 'b'] + $first, ['browser' => 'a'] + self::show()],
            [],
            [],
            $place,
        ];
    }

    private static function variantScenarios(): \Generator
    {
        $place = [self::place('variants')];
        foreach (['person', 'company', 'skip'] as $kind) {
            yield 'variants of ' . $kind => [
                [
                    self::show(),
                    self::send('variants', ['kind' => $kind, 'note' => ''], 1),
                    self::send('variants', ['kind' => $kind, 'note' => 'x'], 1),
                    self::send('variants', ['tax' => '', 'birthday' => 'today', 'step' => 's'], 2),
                    self::send('variants', ['tax' => '1', 'birthday' => 'today', 'step' => 's'], 2),
                    self::send('variants', [], 1),
                    self::send('variants', ['tax' => '2'], 0),
                    self::send('variants', ['kind' => 'person', 'note' => ''], 1),
                ],
                [],
                [],
                $place,
            ];
        }
        yield 'variants in German' => [[self::show('/de/formular'), self::send('variants', ['kind' => 'person', 'note' => 'x'], 1)], [], [], $place];
        yield 'back over a disabled page' => [
            [self::show(), self::send('variants', ['kind' => 'skip', 'note' => ''], 1), self::send('variants', [], 1), self::send('variants', ['kind' => 'skip'], 2)],
            [],
            [],
            $place,
        ];
    }

    private static function labelScenarios(): \Generator
    {
        $place = [self::place('labels')];
        $steps = [
            self::send('labels', ['by-form' => '', 'by-element' => 'toolong', 'options' => 'a'], 1),
            self::send('labels', ['by-form' => 'x', 'by-element' => 'four', 'options' => 'b'], 1),
        ];
        yield 'labels' => [[self::show(), ...$steps], [], [], $place];
        yield 'labels in German' => [[self::show('/de/formular'), ...$steps], [], [], $place];
        yield 'labels of TypoScript' => [
            [self::show(), ...$steps],
            [],
            [
                'plugin.tx_form._LOCAL_LANG.default.element\.by-element\.properties\.label = From TypoScript',
                'plugin.tx_form._LOCAL_LANG.default.validation\.error\.1238108067 = TypoScript',
            ],
            $place,
        ];
        yield 'overrides of TypoScript' => [
            [self::show()],
            [],
            [
                'plugin.tx_form.settings.formDefinitionOverrides.labels {',
                '  label = Overridden',
                '  renderables.0.renderables.0.label = Not by a file',
                '  renderables.0.renderables.0.renderingOptions.enabled = 0',
                '  renderables.0.renderables.1.properties.elementDescription = TEXT',
                '  renderables.0.renderables.1.properties.elementDescription.value = Rendered',
                '  renderables.0.renderables.1.properties.elementDescription.wrap = <b>|</b>!',
                '}',
            ],
            $place,
        ];
        yield 'labels in the form' => [
            [self::show(), self::send('pages', ['one' => 'x'], 1)],
            [],
            ['plugin.tx_form.settings.formDefinitionOverrides.pages.renderingOptions.submitButtonLabel = Go'],
            [self::place('pages')],
        ];
    }

    private static function honeypotScenarios(): \Generator
    {
        foreach (['honeypot', 'hidden-honeypot'] as $form) {
            $place = [self::place($form)];
            yield $form => [
                [
                    self::show(),
                    self::show(),
                    self::send($form, ['one' => 'x'], 1),
                    self::send($form, ['two' => 'y'], 2),
                    self::send($form, [], 0),
                ],
                [],
                [],
                $place,
            ];
        }
        $place = [self::place('honeypot')];
        $trap = static fn(mixed $value, array $values, int $page): array => self::send('honeypot', $values + ['{honeypot}' => $value], $page);
        yield 'honeypot left empty' => [[self::show(), $trap('', ['one' => 'x'], 1), $trap('', ['two' => 'y'], 2)], [], [], $place];
        yield 'honeypot filled' => [[self::show(), $trap('spam', ['one' => 'x'], 1), $trap('0', ['one' => 'x'], 1), $trap('', ['one' => 'x'], 1), $trap('spam', ['two' => 'x'], 2)], [], [], $place];
        yield 'honeypot filled on the way back' => [[self::show(), $trap('', ['one' => 'x'], 1), $trap('spam', ['two' => 'x'], 0)], [], [], $place];
        yield 'honeypot as list' => [[self::show(), $trap(['a'], ['one' => 'x'], 1)], [], [], $place];
        yield 'state of the form before the honeypot' => [
            [
                self::show('/two'),
                self::send('honeypot', ['one' => 'x'], 1, ['internal' => ['__state' => self::signed(-1, [], [])]], 12),
                self::send('honeypot', ['one' => 'x'], 1, ['internal' => ['__state' => self::signed(0, [], [])]], 12),
                self::send('honeypot', ['one' => 'x'], 1, ['internal' => ['__state' => self::signed(0, [], [0 => 'known']), 'known' => 'spam']], 12),
            ],
            [],
            [],
            [self::place('honeypot', 'uid = 12')],
        ];
    }

    private static function definitionScenarios(): \Generator
    {
        foreach (['disabled-first', 'no-pages', 'unknown-element', 'unknown-strict', 'unknown-prototype', 'no-renderer', 'no-class', 'page-as-element', 'element-as-page', 'duplicate', 'wrong-option', 'wrong-validator', 'no-templates'] as $form) {
            yield 'definition ' . $form => [[self::show()], [], [], [self::place($form)]];
        }
        foreach (['EXT:rust_oracle_formfrontend/Resources/Private/Forms/missing.form.yaml', 'EXT:rust_oracle_formfrontend/composer.json', 'EXT:rust_oracle_formfrontend/Resources/Private/Forms/../Forms/pages.form.yaml', '1:/readme.txt', '1:/form_definitions/none.form.yaml', '99', '/etc/passwd', 'EXT:core/composer.json'] as $form) {
            yield 'form of ' . $form => [[self::show()], [], [], [self::place($form)]];
        }
    }

    /**
     * Forms in templates of TypoScript instead of the plugin.
     */
    private static function integrationScenarios(): \Generator
    {
        $template = static fn(string $path, string $identifier, bool $extbase = true): array => [
            $path . ' = FLUIDTEMPLATE',
            $path . '.file = EXT:rust_oracle_formfrontend/Resources/Private/Templates/Integration.fluid.html',
            $path . '.settings.persistenceIdentifier = ' . self::FORMS . 'pages.form.yaml',
            $path . '.settings.formIdentifier = ' . $identifier,
            ...($extbase ? [
                $path . '.extbase.pluginName = Formframework',
                $path . '.extbase.controllerExtensionName = Form',
                $path . '.extbase.controllerName = FormFrontend',
                $path . '.extbase.controllerActionName = render',
            ] : []),
        ];
        $form = static fn(string $name): array => [self::show('/thanks'), self::sendAs($name, ['one' => 'x'], 1), self::show('/thanks'), self::sendAs($name, ['one' => ''], 1)];
        yield 'form in a template' => [$form('simple'), [], $template('page.20', 'simple')];
        yield 'form in a cached object' => [$form('cached'), [], ['page.20 = COA', ...$template('page.20.10', 'cached')]];
        yield 'form in an uncached object' => [$form('uncached'), [], ['page.20 = COA_INT', ...$template('page.20.10', 'uncached')]];
        yield 'form in a template without Extbase' => [[self::show('/thanks')], [], $template('page.20', 'plain', false)];
        yield 'form in a plugin of TypoScript' => [
            $form('pages-4'),
            [],
            [
                'page.20 = EXTBASEPLUGIN',
                'page.20.extensionName = Form',
                'page.20.pluginName = Formframework',
                'page.20.settings.persistenceIdentifier = ' . self::FORMS . 'pages.form.yaml',
            ],
        ];
    }

    private static function sendAs(string $name, array $values, int $page): array
    {
        $step = self::send('form', $values, $page);
        return json_decode(str_replace('form-10', $name, json_encode($step)), true);
    }

    private static function eventScenarios(): \Generator
    {
        $steps = [
            self::show(),
            self::send('honeypot', ['one' => ''], 1),
            self::send('honeypot', ['one' => 'x'], 1),
            self::send('honeypot', ['two' => 'y'], 2),
            self::send('honeypot', [], 1),
        ];
        foreach (['record', 'modify', 'jump'] as $mode) {
            yield 'events: ' . $mode => [$steps, ['EXTCONF' => ['rust_oracle_formfrontend' => $mode]], [], [self::place('honeypot')]];
        }
        yield 'events: markup' => [[self::show()], ['EXTCONF' => ['rust_oracle_formfrontend' => 'record']], [], [self::place('markup')]];
    }

    /**
     * A state as the form signs it.
     */
    protected static function signed(int $page, array $values, array $honeypots, ?string $key = null, string $scope = 'TYPO3\\CMS\\Form\\Security\\HashScope::__state'): string
    {
        $class = \TYPO3\CMS\Form\Domain\Runtime\FormState::class;
        $body = '';
        foreach (['lastDisplayedPageIndex' => $page, 'formValues' => $values, 'honeypotNames' => $honeypots] as $name => $value) {
            $body .= serialize("\0*\0" . $name) . serialize($value);
        }
        $state = base64_encode('O:' . strlen($class) . ':"' . $class . '":3:{' . $body . '}');
        return $state . hash_hmac('sha3-256', $state, ($key ?? self::KEY) . $scope);
    }

    private static function hostileScenarios(): \Generator
    {
        $place = [self::place('pages')];
        $with = static fn(array $internal, array $values = ['one' => 'x'], int|string $page = 1): array => self::send('pages', $values, $page, ['internal' => $internal]);
        $valid = '{field:' . self::NAMESPACE . '[pages-10][__state]}';
        $cases = [
            'state without signature' => ['__state' => base64_encode('O:8:"stdClass":0:{}')],
            'short state' => ['__state' => 'abc'],
            'empty state' => ['__state' => ''],
            'state as list' => ['__state' => ['a']],
            'state with another signature' => ['__state' => $valid . '0'],
            'state before the signature changed' => ['__state' => 'A' . $valid],
            'state with another key' => ['__state' => self::signed(2, ['one' => 'x'], [], 'other')],
            'state with the scope of the session' => ['__state' => self::signed(2, ['one' => 'x'], [], null, 'TYPO3\\CMS\\Form\\Security\\HashScope::__session')],
            'state missing' => ['__state' => null],
            'state of a page that does not exist' => ['__state' => self::signed(9, [], [])],
            'state of a negative page' => ['__state' => self::signed(-5, [], [])],
            'session without signature' => ['__session' => 'abc'],
            'session with another signature' => ['__session' => str_repeat('a', 40) . '|' . str_repeat('0', 64)],
            'session as list' => ['__session' => ['a']],
            'empty session' => ['__session' => ''],
            'session missing' => ['__session' => null],
            'page missing' => ['__currentPage' => null],
            'nothing internal' => ['__currentPage' => null, '__state' => null, '__session' => null],
        ];
        foreach ($cases as $name => $internal) {
            yield $name => [[self::show(), $with($internal)], [], [], $place];
        }
        yield 'session of another form' => [[self::show(), $with([]), $with(['__state' => '{field:' . self::NAMESPACE . '[pages-10][__session]}'], ['two' => '1'], 2)], [], [], $place];
        yield 'values of other elements' => [
            [self::show(), $with([], ['one' => 'x', 'two' => 'injected', 'three' => 'injected', 'unknown' => 'injected', '__unknown' => 'x']), $with([], ['two' => '1', 'one' => 'changed'], 2), $with([], ['three' => 'y'], 3)],
            [],
            [],
            $place,
        ];
        yield 'lists instead of values' => [
            [self::show(), $with([], ['one' => ['a' => ['b' => 'c']]]), $with([], ['one' => 'x']), $with([], ['two' => ['1'], 'list' => 'a'], 2), $with([], ['two' => '1', 'list' => ['c' => ['d' => 'e'], 'unknown']], 2)],
            [],
            [],
            $place,
        ];
        yield 'markup in values' => [
            [self::show(), $with([], ['one' => '"><script>alert(1)</script>']), $with([], ['two' => '\'"><img src=x onerror=alert(1)>', 'list' => ['<b>']], 2), $with([], ['two' => '1', 'list' => ['<b>x</b>', 'a']], 2), $with([], ['three' => '{f:cObject(typoscriptObjectPath: \'lib.x\')} {one}'], 3)],
            [],
            [],
            $place,
        ];
        yield 'invalid UTF-8 and control characters' => [[self::show(), $with([], ['one' => "a\0b\u{202e}c\u{fffd}"]), $with([], ['two' => "1\0"], 2)], [], [], $place];
        yield 'form as text' => [[self::show(), ['method' => 'POST', 'url' => 'http://website.local{action}', 'body' => [self::NAMESPACE => ['pages-10' => 'text']]]], [], [], $place];
        yield 'form missing' => [[self::show(), ['method' => 'POST', 'url' => 'http://website.local{action}', 'body' => [self::NAMESPACE => ['other' => ['one' => 'x']]]]], [], [], $place];
        yield 'values with GET' => [
            [self::show(), self::get_('/form?{cHash:id=2&' . http_build_query([self::NAMESPACE => ['action' => 'perform', 'pages-10' => ['one' => 'x', '__currentPage' => '1', '__state' => self::signed(2, ['one' => 'y'], [])]]], '', '&', PHP_QUERY_RFC3986) . '}')],
            [],
            [],
            $place,
        ];
        yield 'submitted to the cached action' => [
            [self::show(), self::send('pages', ['one' => 'x'], 1, ['url' => 'http://website.local/form'])],
            [],
            [],
            $place,
        ];
        yield 'submitted to the cached action before anything is in the cache' => [
            [self::post([self::NAMESPACE => ['pages-10' => ['one' => 'x', '__currentPage' => '1', '__state' => self::signed(0, [], [])]]], [], '/form')],
            [],
            [],
            $place,
        ];
        yield 'an unknown action' => [
            [self::get_('/form?{cHash:id=2&' . http_build_query([self::NAMESPACE => ['action' => 'delete']], '', '&', PHP_QUERY_RFC3986) . '}')],
            [],
            [],
            $place,
        ];
        yield 'state of the last page' => [[self::show(), $with(['__state' => self::signed(3, ['one' => 'x', 'two' => '1', 'three' => 'y'], [])], [], 4)], [], [], $place];
    }
}
