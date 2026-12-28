<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Form;

require_once __DIR__ . '/FormContentElementOracleTest.php';

/**
 * Records changes of form definitions in the file module, past the storage of the forms: only what keeps a checked
 * form is allowed.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/form/oracle/FormFileListOracleTest.php
 */
final class FormFileListOracleTest extends FormContentElementOracleTest
{
    protected const FIXTURE = '../../../form/tests/fixtures/form-file-list.json';

    protected const FORM_FILES = [
        'form_definitions/_recycler_/old.form.yaml' => "type: Form\nidentifier: old\nlabel: Old\n",
    ] + parent::FORM_FILES;

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $ajax = static fn(string $path, array $body, array $files = []): array => [
            'POST',
            $https . '/typo3/ajax' . $path . '?token={token:/typo3/ajax' . $path . '}',
            array_filter(['body' => $body, 'files' => $files]),
        ];
        $process = static fn(string $command, array $data, array $files = [], string $existing = 'cancel'): array => $ajax(
            '/file/process',
            ['data' => [$command => [$data]], 'overwriteExistingFiles' => $existing],
            $files
        );
        $rename = static fn(string $identifier, string $name): array => $ajax('/resource/rename', ['identifier' => $identifier, 'resourceName' => $name]);
        $upload = static fn(string $name): array => ['upload_1' => ['name' => $name, 'type' => 'text/yaml', 'content' => "type: Form\nidentifier: evil\nlabel: Evil\n"]];
        $forms = '1:/form_definitions/';
        $steps = [
            $process('newfile', ['data' => 'new.form.yaml', 'target' => $forms]),
            $process('newfile', ['data' => 'NEW.FORM.YAML', 'target' => $forms]),
            $process('newfile', ['data' => 'form.yaml', 'target' => $forms]),
            $process('newfile', ['data' => 'new.yaml', 'target' => $forms]),
            $process('editfile', ['data' => "type: Form\nidentifier: evil\n", 'target' => $forms . 'contact.form.yaml']),
            $process('editfile', ['data' => 'changed: true', 'target' => $forms . 'other.yaml']),
            $process('rename', ['data' => $forms . 'other.yaml', 'target' => 'other.form.yaml']),
            $rename($forms . 'other.yaml', 'other.form.yaml'),
            $rename($forms . 'other.yaml', 'other.Form.Yaml'),
            $rename($forms . 'plain.form.yaml', 'renamed.form.yaml'),
            $rename($forms . 'plain.form.yaml', 'plain.yaml'),
            $process('upload', ['data' => '1', 'target' => $forms], $upload('evil.form.yaml')),
            $process('upload', ['data' => '1', 'target' => $forms], $upload('EVIL.Form.yaml')),
            $process('upload', ['data' => '1', 'target' => $forms], $upload('contact.form.yaml'), 'replace'),
            $process('upload', ['data' => '1', 'target' => $forms], $upload('contact.form.yaml'), 'rename'),
            $process('upload', ['data' => '1', 'target' => $forms], $upload('evil.yaml')),
            $process('replace', ['data' => '1', 'uid' => $forms . 'contact.form.yaml', 'keepFilename' => '1'], ['replace_1' => $upload('contact.form.yaml')['upload_1']]),
            $process('move', ['data' => $forms . 'contact.form.yaml', 'target' => $forms . 'team/']),
            $process('move', ['data' => $forms . 'evil.yaml', 'target' => $forms . 'team/']),
            $process('copy', ['data' => $forms . 'twice.form.yaml', 'target' => $forms . 'team/']),
            $process('copy', ['data' => $forms . 'twice.form.yaml', 'target' => $forms]),
            $process('delete', ['data' => $forms . 'broken.form.yaml']),
            $process('move', ['data' => $forms . '_recycler_/old.form.yaml', 'target' => $forms]),
            $process('delete', ['data' => $forms . 'noform.form.yaml']),
        ];
        foreach (['admin', 'forms', 'reader'] as $user) {
            yield $user => [[...self::start($user), ...$steps]];
            yield $user . ' menus' => [[...self::start($user), ...array_map(static fn(string $file): array => [
                'GET',
                $https . '/typo3/ajax/context-menu?token={token:/typo3/ajax/context-menu}&table=sys_file&uid=' . rawurlencode($forms . $file),
                [],
            ], ['contact.form.yaml', 'other.yaml', 'team/', 'missing.form.yaml'])]];
        }
    }
}
