<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Form;

use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/FormManagerOracleTest.php';

/**
 * Records the form manager while forms may be saved to and deleted from the folder of an extension, of which the
 * instance has a copy.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/form/oracle/FormExtensionStorageOracleTest.php
 */
final class FormExtensionStorageOracleTest extends FormManagerOracleTest
{
    protected const FIXTURE = '../../../form/tests/fixtures/form-extension-storage.json';

    protected const FILE_ROOTS = ['fileadmin', 'typo3conf/ext/form_writable'];

    protected function setUp(): void
    {
        $this->testExtensionsToLoad[] = 'crates/form/oracle/Extensions/form_writable';
        parent::setUp();
    }

    protected function provideInstance(): void
    {
        parent::provideInstance();
        $extension = $this->instancePath . '/typo3conf/ext/form_writable';
        is_link($extension) ? unlink($extension) : GeneralUtility::rmdir($extension, true);
        $source = __DIR__ . '/Extensions/form_writable';
        $files = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($source, \FilesystemIterator::SKIP_DOTS));
        foreach ($files as $file) {
            $target = $extension . substr($file->getPathname(), strlen($source));
            GeneralUtility::mkdir_deep(dirname($target));
            copy($file->getPathname(), $target);
        }
        $paths = new \RecursiveIteratorIterator(
            new \RecursiveDirectoryIterator($extension, \FilesystemIterator::SKIP_DOTS),
            \RecursiveIteratorIterator::CHILD_FIRST
        );
        foreach ($paths as $path) {
            touch($path->getPathname(), self::MTIME);
        }
        touch($extension, self::MTIME);
    }

    public static function scenarios(): \Generator
    {
        $manager = self::manager(...);
        $folder = 'EXT:form_writable/Resources/Private/Forms/';
        $create = static fn(string $name, string $storage, string $location): array => $manager('controller=FormManager&action=create', [
            'formName' => $name, 'templatePath' => '', 'prototypeName' => 'standard', 'storage' => $storage, 'storageLocation' => $location,
        ]);
        $duplicate = static fn(string $form, string $location): array => $manager('controller=FormManager&action=duplicate', [
            'formName' => 'Copy', 'formPersistenceIdentifier' => $form, 'storage' => 'extension', 'storageLocation' => $location,
        ]);
        $delete = static fn(string $form): array => $manager('controller=FormManager&action=delete', ['formPersistenceIdentifier' => $form]);
        $steps = [
            $create('New <b>form</b>', 'extension', $folder),
            $create('New form', 'extension', rtrim($folder, '/')),
            $create('../../Other/evil', 'extension', $folder),
            $create('Location', 'extension', $folder . 'Sub/'),
            $create('Location', 'extension', $folder . '../Other/'),
            $create('Location', 'extension', 'EXT:form_writable/Resources/Private/Other/'),
            $create('Location', 'extension', 'EXT:form_writable/'),
            $create('Location', 'extension', 'EXT:form_writable/Resources/Private/Forms/%2e%2e/'),
            $create('Location', 'extension', 'EXT:form/Resources/Private/'),
            $create('Mixed', 'database', $folder),
            $create('Mixed', 'filemount', $folder),
            $duplicate($folder . 'writable.form.yaml', $folder),
            $duplicate(self::CONTACT, $folder),
            $duplicate('1', $folder),
            $duplicate($folder . 'Sub/sub.form.yaml', $folder),
            $duplicate($folder . '../Other/outside.form.yaml', $folder),
            $delete($folder . '../Other/outside.form.yaml'),
            $delete('EXT:form_writable/Resources/Private/Other/outside.form.yaml'),
            $delete($folder . 'Sub/sub.form.yaml'),
            $delete('EXT:form_writable/composer.json'),
            $delete($folder . 'missing.form.yaml'),
            $delete($folder . 'writable.form.yaml'),
            $delete($folder . 'writable.form.yaml'),
        ];
        foreach (['admin', 'nomount'] as $user) {
            yield $user . ' extension' => [[...self::open($user), ...$steps]];
        }
    }
}
