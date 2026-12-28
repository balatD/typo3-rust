<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Form;

use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/FormManagerOracleTest.php';

/**
 * Records the form editor: the page with its configuration, saving with changed, forged and hostile definitions, and
 * the preview of a page; with the files, the records and the cached pages afterwards.
 *
 * All answers of the editor are compared. Not compared are the six requests each scenario starts with: the login form,
 * the main page, the record list and the three website pages that fill the page cache.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/form/oracle/FormEditorOracleTest.php
 */
class FormEditorOracleTest extends FormManagerOracleTest
{
    protected const FIXTURE = '../../../form/tests/fixtures/form-editor.json';

    protected const EDITOR = '/typo3/module/form/editor';

    protected const ALL = '1:/form_definitions/all.form.yaml';

    protected const FORM_FILES = [
        'form_definitions/all.form.yaml' => <<<'YAML'
            # A comment that stays
            #  and another one

            type: Form
            identifier: all
            label: 'All <i>elements</i>'
            prototypeName: standard
            custom: 'not offered'
            renderingOptions:
              submitButtonLabel: Send
              additionalParams: { a: 1, b: 1.5, c: true, e: [] }
            finishers:
              -
                identifier: EmailToReceiver
                options:
                  subject: New
                  recipientAddress: old@example.com
                  recipientName: 'Old name'
                  carbonCopyAddress: copy@example.com
                  senderAddress: '{email}'
                  format: html
                  translation:
                    language: ''
              -
                identifier: Confirmation
                options:
                  message: '<p>Thank <strong>you</strong> <u>very</u> <script>alert(1)</script>much</p>'
                  contentElementUid: ''
              -
                identifier: Redirect
                options: { pageUid: '21', additionalParameters: '' }
              -
                identifier: Own
                options: { secret: 'not offered' }
            renderables:
              -
                type: Page
                identifier: page-1
                label: Step
                renderables:
                  -
                    type: Text
                    identifier: text-1
                    label: 'Text <b>bold</b>'
                    defaultValue: ''
                    properties:
                      fluidAdditionalAttributes: { placeholder: 'Your "text"', pattern: '[a-z]+' }
                      elementDescription: Description
                      own: { deep: value }
                    validators:
                      - { identifier: NotEmpty }
                      - { identifier: StringLength, options: { minimum: '1', maximum: '10' } }
                  -
                    type: Email
                    identifier: email
                    label: Email
                    validators:
                      - { identifier: EmailAddress }
                  -
                    type: SingleSelect
                    identifier: select-1
                    label: Select
                    properties: { prependOptionLabel: Please, options: { b: Second, a: First, 1: One } }
                    defaultValue: a
                  -
                    type: MultiCheckbox
                    identifier: multi-1
                    label: Multi
                    properties: { options: { x: X, y: Y } }
                    defaultValue: [x]
                  -
                    type: Checkbox
                    identifier: checkbox-1
                    label: 'I <strong>agree</strong> to the <a href="t3://page?uid=21">terms</a> <img src="x" onerror="alert(1)">'
                  -
                    type: StaticText
                    identifier: static-1
                    label: Static
                    properties: { text: "<p>One</p>\n<ul><li>Two</li></ul>" }
                  -
                    type: Fieldset
                    identifier: fieldset-1
                    label: Group
                    renderables:
                      -
                        type: GridRow
                        identifier: row-1
                        label: Row
                        renderables:
                          - { type: Textarea, identifier: textarea-1, label: Area, properties: { gridColumnClassAutoConfiguration: { viewPorts: { lg: { numbersOfColumnsToUse: '6' } } } } }
                          - { type: Date, identifier: date-1, label: Date }
                          - { type: ContentElement, identifier: element-1, label: 'My content', properties: { contentElementUid: '201' } }
                          - { type: LockedElement, identifier: locked-1, label: Locked, validators: [{ identifier: NotEmpty }] }
                  -
                    type: OwnElement
                    identifier: own-1
                    label: Own
                    properties: { own: value }
              - { type: SummaryPage, identifier: summary, label: Summary }
            YAML,
        'form_definitions/null.form.yaml' => "type: Form\nidentifier: 'null'\nlabel: 'With null'\nprototypeName: standard\nown: null\n",
    ] + parent::FORM_FILES;

    /**
     * `{formDefinition:<operations>}` is the definition of the latest response as the editor sends it back, after the
     * operations: a list of [path, value], [path, null, path of the value], or [path] for a value to remove. As base64 of JSON.
     */
    protected static function definition(array ...$operations): string
    {
        return '{formDefinition:' . base64_encode(json_encode($operations, JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION)) . '}';
    }

    protected function setUp(): void
    {
        $this->testExtensionsToLoad[] = 'crates/form/oracle/Extensions/form_editing';
        $this->configurationToUseInTestInstance['LANG']['availableLocales'] = ['de'];
        parent::setUp();
    }

    protected function provideInstance(): void
    {
        parent::provideInstance();
        $content = $this->get(ConnectionPool::class)->getConnectionForTable('tt_content');
        foreach ([
            211 => [22, self::flexForm('1:/form_definitions/missing.form.yaml', '1')],
            212 => [22, ''],
            213 => [22, self::flexForm('', '')],
            214 => [22, self::flexForm('1:/secret/hidden.form.yaml', '')],
            215 => [22, self::flexForm('3', '')],
            216 => [22, self::flexForm('999', '')],
            217 => [22, self::flexForm('4', '')],
            218 => [30, self::flexForm('6', '')],
            219 => [22, self::flexForm('1:/form_definitions/other.yaml', '')],
            220 => [22, self::flexForm('99:/x.form.yaml', '')],
            221 => [22, self::flexForm('EXT:missing/x.form.yaml', '')],
            222 => [22, self::flexForm('NEW1', '')],
        ] as $uid => [$pid, $flexForm]) {
            $content->insert('tt_content', [
                'uid' => $uid, 'pid' => $pid, 'sorting' => $uid, 'CType' => 'form_formframework', 'header' => 'Form ' . $uid,
                'pi_flexform' => $flexForm, 'tstamp' => 1700000000, 'crdate' => 1700000000,
            ]);
        }
    }

    protected function observedTables(): array
    {
        // One request in a second, so that the times of the systems are assigned to the same request
        time_sleep_until(time() + 1);
        return parent::observedTables();
    }

    protected function environment(): array
    {
        return parent::environment() + ['exactMessages' => true];
    }

    protected function resolvePlaceholders(mixed $value, array $bodies, array $locations): mixed
    {
        if (!is_string($value) || !str_starts_with($value, '{formDefinition:')) {
            return parent::resolvePlaceholders($value, $bodies, $locations);
        }
        $operations = json_decode(base64_decode(substr($value, 16, -1)), true);
        foreach (array_reverse($bodies) as $body) {
            $start = strpos($body, '"formDefinition":{');
            if ($start === false) {
                continue;
            }
            $definition = json_decode(self::jsonObject(substr($body, $start + 17)), true);
            foreach ($operations as $operation) {
                if (isset($operation[2])) {
                    $operation[1] = array_reduce($operation[2], static fn(array $value, string|int $key): mixed => $value[$key], $definition);
                }
                $path = $operation[0];
                $last = array_pop($path);
                $pointer = &$definition;
                foreach ($path as $segment) {
                    $pointer = &$pointer[$segment];
                }
                if (count($operation) === 1) {
                    unset($pointer[$last]);
                } else {
                    $pointer[$last] = $operation[1];
                }
                unset($pointer);
            }
            return json_encode($definition, JSON_THROW_ON_ERROR);
        }
        return '';
    }

    /** The JSON object a text starts with. */
    private static function jsonObject(string $text): string
    {
        $depth = 0;
        $inString = false;
        for ($index = 0; ; $index++) {
            $character = $text[$index];
            if ($inString) {
                if ($character === '\\') {
                    $index++;
                } elseif ($character === '"') {
                    $inString = false;
                }
            } elseif ($character === '"') {
                $inString = true;
            } elseif ($character === '{') {
                $depth++;
            } elseif ($character === '}' && --$depth === 0) {
                return substr($text, 0, $index + 1);
            }
        }
    }

    protected static function editor(string $query, ?array $body = null): array
    {
        $https = 'https://localhost';
        return [
            $body === null ? 'GET' : 'POST',
            $https . self::EDITOR . '?token={token:' . self::EDITOR . '}' . ($query !== '' ? '&' . $query : ''),
            ['headers' => ['Referer' => $https . '/typo3/main']] + ($body !== null ? ['body' => $body] : []),
        ];
    }

    protected static function load(string $form): array
    {
        return self::editor('formPersistenceIdentifier=' . rawurlencode($form));
    }

    protected static function save(string $form, string $definition): array
    {
        return self::editor('controller=FormEditor&action=saveForm', ['formPersistenceIdentifier' => $form, 'formDefinition' => $definition]);
    }

    protected static function preview(string $definition, int|string $page = 0, array $more = []): array
    {
        return self::editor('controller=FormEditor&action=renderFormPage', ['formDefinition' => $definition, 'pageIndex' => (string)$page] + $more);
    }

    public static function scenarios(): \Generator
    {
        $file = static fn(string $name): string => self::FORMS . $name . '.form.yaml';
        $page = ['renderables', 0];
        $element = static fn(int $index, string|int ...$path): array => ['renderables', 0, 'renderables', $index, ...$path];
        $all = static fn(array ...$operations): array => self::save(self::ALL, self::definition(...$operations));
        $new = static fn(string $type, array $more = []): array => [$element(8), ['type' => $type, 'identifier' => strtolower($type) . '-9', 'label' => 'New'] + $more];

        $pages = [
            self::load(self::ALL),
            self::load('1'),
            self::editor('formPersistenceIdentifier=1&prototypeName=standard&returnUrl=/typo3/main'),
            self::editor('formPersistenceIdentifier=1&prototypeName=missing'),
            self::editor(''),
            ...array_map(static fn(string $form): array => self::load($form), [
                self::SURVEY, '1:/secret/hidden.form.yaml', '1:/form_definitions/../secret/hidden.form.yaml', $file('missing'), $file('prototype'), $file('linked/hidden'),
                '1:/form_definitions/other.yaml', '3', '4', '6', '999', 'NEW1', "1:/form_definitions/plain.form.yaml\0",
            ]),
        ];
        foreach (['admin', 'forms', 'reader', 'nomount'] as $user) {
            yield $user . ' pages' => [[...self::open($user), ...$pages]];
        }

        $changes = [
            $all(),
            $all([['label'], 'Changed <b>label</b>'], [$element(0, 'label'), 'A <script>alert(1)</script> label']),
            $all([$element(0, 'properties', 'fluidAdditionalAttributes', 'placeholder'), "colon: 'quote' \"double\" # hash\n- item"]),
            $all([$element(0, 'defaultValue'), '&anchor'], [$element(1, 'defaultValue'), '!php/object:O:8:"stdClass":0:{}'], [$element(2, 'label'), '{{ x }}']),
            $all([$element(2, 'properties', 'options'), [['_label' => 'Z', '_value' => 'z'], ['_label' => 'A', '_value' => 'a'], ['_label' => 'Ten', '_value' => '10']]]),
            $all([$element(4, 'label'), 'I <strong>agree</strong> <em>x</em> <a href="javascript:alert(1)" onclick="x()">link</a> <a href="t3://page?uid=21" target="_blank">page</a><svg onload="x">']),
            $all([$element(5, 'properties', 'text'), '<p style="color:red">One</p><script>x</script><ol><li>Two</li></ul>']),
            $all([['finishers', 1, 'options', 'message'], '<p>Bye <strong>now</strong></p><iframe src="x"></iframe>']),
            $all($new('Text')),
            $all($new('Textarea', ['defaultValue' => 'x', 'properties' => ['elementDescription' => 'New one']])),
            $all($new('Checkbox', ['validators' => [['identifier' => 'NotEmpty']]])),
            $all([$element(1)], [$element(0, 'validators', 1)]),
            $all([['finishers', 4], ['identifier' => 'DeleteUploads']]),
            $all([['finishers', 4], ['identifier' => 'EmailToSender', 'options' => ['subject' => 'Hello', 'recipients' => [['_value' => '{email}', '_label' => '']], 'format' => 'html']]]),
            $all([[...$page, 'label'], ''], [$element(3, 'defaultValue')]),
        ];
        $forgeries = [
            'the identifier' => [[['identifier'], 'other']],
            'the prototype' => [[['prototypeName'], 'missing']],
            'no prototype' => [[['prototypeName']]],
            'no signature of the identifier' => [[['_orig_identifier']]],
            'empty signature of the identifier' => [[['_orig_identifier', 'hmac'], '']],
            'identifier with its history' => [[['identifier'], 'other'], [['_orig_identifier', 'value'], 'other']],
            'signature that is no array' => [[['_orig_identifier'], 'text']],
            'signature that is no text' => [[['_orig_identifier', 'hmac'], ['a']]],
            'a property that is not offered' => [[['custom'], 'changed']],
            'a deep property that is not offered' => [[$element(0, 'properties', 'own', 'deep'), 'changed']],
            'a new property that is not offered' => [[$element(0, 'properties', 'evil'), 'x']],
            'a new option of the form' => [[['renderingOptions', 'controllerAction'], 'evil']],
            'a removed signature' => [[$element(0, 'properties', 'own', '_orig_deep')]],
            'another type of the value' => [[['renderingOptions', 'additionalParams', 'a'], '1']],
            'the type of an element' => [[$element(0, 'type'), 'FileUpload']],
            'the type of an element nobody can create' => [[$element(7, 'type'), 'OtherElement']],
            'an element nobody can create' => [[$element(7, 'properties', 'own'), 'changed']],
            'a new element nobody can create' => [$new('OwnElement')],
            'a new unknown element' => [$new('Unknown', ['properties' => ['a' => 'b']])],
            'an element without type' => [[$element(8), ['identifier' => 'x']]],
            'an element without identifier' => [[$element(8), ['type' => 'Text', 'label' => 'x']]],
            'an element that is no array' => [[$element(8), 'text']],
            'the option of an own finisher' => [[['finishers', 3, 'options', 'secret'], 'changed']],
            'a new own finisher' => [[['finishers', 4], ['identifier' => 'Own', 'options' => ['secret' => 'x']]]],
            'a finisher of its class' => [[['finishers', 4], ['identifier' => 'Closure', 'options' => ['closure' => 'phpinfo']]]],
            'SaveToDatabase' => [[['finishers', 4], ['identifier' => 'SaveToDatabase', 'options' => ['table' => 'be_users', 'elements' => ['text-1' => ['mapOnDatabaseColumn' => 'admin']]]]]],
            'an option a finisher does not offer' => [[['finishers', 0, 'options', 'templateName'], 'Evil']],
            'the implementation of a finisher' => [[['finishers', 0, 'implementationClassName'], 'Evil']],
            'a value that is not in the list' => [[['finishers', 0, 'options', 'format'], 'evil']],
            'an option of a validator' => [[$element(0, 'validators', 1, 'options', 'evil'), 'x']],
            'an unknown validator' => [[$element(0, 'validators', 2), ['identifier' => 'Evil', 'options' => ['a' => 'b']]]],
            'a validator without identifier' => [[$element(0, 'validators', 2), ['options' => ['a' => 'b']]]],
            'a hidden signature' => [[$element(0, 'properties', '_orig_evil'), ['value' => 'x', 'hmac' => 'x']]],
            'a property named like a signature' => [[$element(0, 'properties', '_orig_evil'), 'x']],
            'a nested renderable of the form' => [[$element(0, 'renderables'), [['type' => 'OwnElement', 'identifier' => 'x', 'properties' => ['own' => 'x']]]]],
            'another form' => [[['_formPersistenceIdentifier'], '1']],
            'the signature of another property' => [[$element(0, 'properties', 'evil'), 'value'], [$element(0, 'properties', '_orig_evil'), null, $element(0, 'properties', 'own', '_orig_deep')]],
            'the signature of another element' => [[$element(1, 'properties', 'own'), null, $element(0, 'properties', 'own')]],
            'the signature of another finisher' => [[['finishers', 0, 'options', 'secret'], null, ['finishers', 3, 'options', 'secret']], [['finishers', 0, 'options', '_orig_secret'], null, ['finishers', 3, 'options', '_orig_secret']]],
            'an empty signature' => [[$element(0, 'properties', 'own', '_orig_deep', 'hmac'), '']],
            'a new element that is not as the editor creates it' => [$new('ContentElement', ['properties' => ['contentElementUid' => '201']])],
            'the label of an element with a default' => [[$element(6, 'renderables', 0, 'renderables', 2, 'label'), 'Changed']],
            'a validator of an element nobody can create' => [[$element(6, 'renderables', 0, 'renderables', 3, 'validators', 1), ['identifier' => 'NotEmpty']]],
            'elements that are no list' => [[[...$page, 'renderables'], 'text']],
            'finishers that are no list' => [[['finishers'], 'text']],
            'no form' => [[['_formPersistenceIdentifier']]],
        ];
        foreach (['admin', 'forms'] as $user) {
            yield $user . ' changes' => [[...self::open($user), self::load(self::ALL), ...$changes, self::load(self::ALL)]];
        }
        // What the editor offers besides the property of an inspector field
        $finisher = static fn(string $identifier, array $options): array => [['finishers', 4], ['identifier' => $identifier, 'options' => $options]];
        yield 'forms offers' => [[
            ...self::open('forms'),
            self::load(self::ALL),
            $all($new('Text', ['properties' => ['fluidAdditionalAttributes' => ['minlength' => '1', 'maxlength' => '10']], 'validators' => [['identifier' => 'StringLength', 'options' => ['minimum' => '1', 'maximum' => '10']]]])),
            $all($new('Text', ['properties' => ['gridColumnClassAutoConfiguration' => ['viewPorts' => ['lg' => ['numbersOfColumnsToUse' => '4']]]]])),
            $all($new('Text', ['properties' => ['gridColumnClassAutoConfiguration' => ['viewPorts' => ['evil' => ['numbersOfColumnsToUse' => '4']]]]])),
            $all($new('MultiSelect', ['properties' => ['options' => [['_label' => 'A', '_value' => 'a']]], 'defaultValue' => ['a']])),
            $all($new('SingleSelect', ['properties' => ['options' => [['_label' => 'A', '_value' => 'a']]], 'defaultValue' => 'a', 'validators' => [['identifier' => 'NotEmpty']]])),
            $all($new('Date', ['properties' => ['fluidAdditionalAttributes' => ['min' => '2020-01-01']], 'validators' => [['identifier' => 'DateRange', 'options' => ['minimum' => '2020-01-01']]]])),
            $all($new('Text', ['validators' => [['identifier' => '']]])),
            $all($finisher('Redirect', ['pageUid' => '', 'additionalParameters' => '', 'fragment' => '', 'errorMessage' => ''])),
            $all($finisher('Redirect', ['pageUid' => '1', 'errorMessage' => 'Changed'])),
            $all($finisher('FlashMessage', ['messageBody' => '', 'messageTitle' => '', 'messageArguments' => '', 'messageCode' => 0, 'severity' => 0])),
            $all($finisher('SaveToDatabase', ['errorMessage' => ''])),
            $all($finisher('Confirmation', ['message' => '', 'contentElementUid' => ''])),
            $all($finisher('', [])),
            $all($new('WithoutSorting')),
            $all($new('UnknownGroup')),
            ...array_map(static fn(array $properties): array => $all($new('Choice', $properties)), [
                ['properties' => ['choice' => 'a']],
                ['properties' => ['choice' => 'evil']],
                ['properties' => ['choice' => 'Option text']],
                ['properties' => ['choice' => 'Auswahl']],
                ['properties' => ['choiceEvil' => 'a']],
                ['properties' => ['note' => 'Default text']],
                ['properties' => ['note' => 'Vorgabe']],
                ['properties' => ['note' => 'Something else']],
                ['validators' => [['identifier' => 'RegularExpression', 'options' => ['regularExpression' => '/a/']]]],
                ['validators' => [['identifier' => 'RegularExpression', 'options' => ['regularExpression' => '/evil/']]]],
                ['validators' => [['identifier' => 'RegularExpression', 'options' => ['regularExpressionEvil' => '/a/']]]],
                ['validators' => [['identifier' => 'NotEmpty']]],
                ['validators' => [['identifier' => '']]],
            ]),
        ]];
        yield 'forms forgeries' => [[
            ...self::open('forms'),
            self::load(self::ALL),
            ...array_map(static fn(array $operations): array => $all(...$operations), array_values($forgeries)),
        ]];

        $targets = [
            self::load(self::CONTACT),
            self::save(self::CONTACT, self::definition([['label'], 'Contact'])),
            self::save($file('plain'), self::definition([['label'], 'Over another form'])),
            self::save('1:/secret/hidden.form.yaml', self::definition()),
            self::save('1:/form_definitions/../secret/hidden.form.yaml', self::definition()),
            self::save('1:/form_definitions/%2e%2e/secret/hidden.form.yaml', self::definition()),
            self::save('1:/form_definitions/evil.php', self::definition()),
            self::save("1:/form_definitions/evil.php\0.form.yaml", self::definition()),
            self::save('1:/form_definitions/other.yaml', self::definition()),
            self::save($file('new'), self::definition()),
            self::save($file('team/new'), self::definition()),
            self::save($file('missing/new'), self::definition()),
            self::save($file('linked/hidden'), self::definition()),
            self::save(self::SURVEY, self::definition()),
            self::save('', self::definition()),
            self::save('999', self::definition()),
            self::save('3', self::definition()),
            self::save('6', self::definition()),
            self::save('NEW1', self::definition()),
            self::load($file('null')),
            self::save($file('null'), self::definition()),
            self::load('1'),
            self::save('1', self::definition([['label'], 'Changed <b>record</b>'], [['finishers', 0, 'options', 'subject'], "Line\nbreak ü €"])),
            self::save('1', self::definition()),
            self::save('1', ''),
            self::save('1', '{"type":'),
            self::save('1', 'null'),
            self::save('1', '[]'),
            self::save('1', '"text"'),
            self::editor('controller=FormEditor&action=saveForm', ['formPersistenceIdentifier' => '1', 'formDefinition' => ['type' => 'Form']]),
            self::editor('controller=FormEditor&action=saveForm', ['formPersistenceIdentifier' => '1']),
            self::editor('controller=FormEditor&action=saveForm&formPersistenceIdentifier=1&formDefinition=%7B%7D'),
        ];
        foreach (['admin', 'forms', 'reader', 'nomount'] as $user) {
            yield $user . ' targets' => [[...self::open($user), ...$targets]];
        }

        // The tokens are valid, the module is gone
        yield 'forms revoked' => [[
            ...self::open('forms'),
            self::load(self::CONTACT),
            self::save(self::CONTACT, self::definition()),
            self::withoutModule(self::load(self::CONTACT)),
            self::save(self::CONTACT, self::definition([['label'], 'Refused'])),
            self::preview(self::definition()),
        ]];

        $noFinishers = [['finishers']];
        $content = static fn(int $index, mixed $uid): array => [$element(8 + $index), ['type' => 'ContentElement', 'identifier' => 'content-' . $index, 'label' => 'Content element', 'properties' => ['contentElementUid' => $uid]]];
        foreach (['admin', 'forms', 'reader', 'nomount'] as $user) {
            yield $user . ' content' => [[
                ...self::open($user),
                self::load(self::CONTACT),
                self::load('1'),
                self::load(self::ALL),
                self::preview(self::definition($noFinishers, $content(0, '201'), $content(1, 202), $content(2, '999'), $content(3, ''))),
                self::preview(self::definition($noFinishers, $content(0, '201'), $content(1, '211'), $content(2, '218'), $content(3, '1')), 0, ['formPersistenceIdentifier' => self::ALL]),
                ...array_map(static fn(int $id): array => ['GET', 'https://localhost/typo3/module/web/layout?token={token:/module/web/layout}&id=' . $id, []], [1, 21, 22, 30]),
            ]];
        }
        yield 'forms previews' => [[
            ...self::open('forms'),
            self::load(self::ALL),
            self::preview(self::definition()),
            self::preview(self::definition($noFinishers)),
            self::preview(self::definition($noFinishers), 1),
            self::preview(self::definition($noFinishers), 2),
            self::preview(self::definition($noFinishers), -1),
            self::preview(self::definition($noFinishers), 'x'),
            self::preview(self::definition($noFinishers), 0, ['prototypeName' => 'standard', 'formPersistenceIdentifier' => self::ALL]),
            self::preview(self::definition($noFinishers), 0, ['prototypeName' => 'missing']),
            self::preview(self::definition($noFinishers, [$element(0, 'label'), 'Changed <script>x</script>'], $new('Password'))),
            self::preview(self::definition($noFinishers, [$element(0, 'properties', 'own', 'deep'), 'forged'])),
            self::preview('{}'),
            self::editor('controller=FormEditor&action=renderFormPage&pageIndex=0&formDefinition=%7B%7D'),
        ]];
    }
}
