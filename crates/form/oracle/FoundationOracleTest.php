<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Form;

use Doctrine\DBAL\Platforms\SQLitePlatform;
use PHPUnit\Framework\Attributes\Test;
use Psr\EventDispatcher\EventDispatcherInterface;
use Psr\Log\NullLogger;
use TYPO3\CMS\Core\Authentication\BackendUserAuthentication;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Core\SystemEnvironmentBuilder;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Localization\LanguageServiceFactory;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Resource\StorageRepository;
use TYPO3\CMS\Core\Site\Entity\Site;
use TYPO3\CMS\Core\Site\Entity\SiteSettings;
use TYPO3\CMS\Core\TypoScript\AST\Node\RootNode;
use TYPO3\CMS\Core\TypoScript\FrontendTypoScript;
use TYPO3\CMS\Core\Utility\ArrayUtility;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Extbase\Configuration\ConfigurationManagerInterface as ExtbaseConfigurationManagerInterface;
use TYPO3\CMS\Form\DependencyInjection\FormYamlCollectorConfigurator;
use TYPO3\CMS\Form\Domain\DTO\FormMetadata;
use TYPO3\CMS\Form\Domain\DTO\SearchCriteria;
use TYPO3\CMS\Form\Domain\ValueObject\FormIdentifier;
use TYPO3\CMS\Form\Mvc\Configuration\ConfigurationManagerInterface;
use TYPO3\CMS\Form\Mvc\Configuration\FormYamlCollector;
use TYPO3\CMS\Form\Mvc\Configuration\InheritancesResolverService;
use TYPO3\CMS\Form\Mvc\Configuration\TypoScriptService;
use TYPO3\CMS\Form\Mvc\Persistence\FormPersistenceManager;
use TYPO3\CMS\Form\Service\DatabaseService;
use TYPO3\CMS\Form\Storage\ExtensionStorageAdapter;
use TYPO3\CMS\Form\Storage\FormDefinitionMetadataExtractor;
use TYPO3\CMS\Form\Storage\JsonObjectKeyOrderPreserver;
use TYPO3\CMS\Form\Storage\StorageAdapterFactory;
use TYPO3\CMS\Form\Tests\Unit\Storage\FormDefinitionMetadataExtractorTest;
use TYPO3\CMS\Frontend\Page\PageInformation;
use TYPO3\CMS\RustOracle\Schema\StoredSchema;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;
use TYPO3Rust\ExtbaseOracle\OracleValues;

require_once __DIR__ . '/../../extbase/oracle/OracleValues.php';
require_once __DIR__ . '/../../schema/oracle/StoredSchema.php';

/**
 * Records the YAML configuration of the form framework and the form definitions of all storages,
 * as the frontend and different backend users see them.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/form/oracle/FoundationOracleTest.php
 */
final class FoundationOracleTest extends FunctionalTestCase
{
    private const TABLES = ['be_users', 'be_groups', 'pages', 'form_definition', 'sys_refindex', 'sys_filemounts', 'sys_file_storage', 'sys_file', 'sys_file_metadata', 'sys_file_reference', 'sys_file_processedfile'];
    private const FORMS = 'EXT:rust_oracle_form/Resources/Private/Forms/';
    private const FIXTURES = 'EXT:form/Tests/Unit/Mvc/Configuration/Fixtures/';

    protected array $coreExtensionsToLoad = ['form'];

    protected array $testExtensionsToLoad = ['crates/form/oracle/Extensions/rust_oracle_form'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['encryptionKey' => '1234123412341234123412341234123412341234123412341234123412341234'],
    ];

    #[Test]
    public function record(): void
    {
        $this->importCSVDataSet(__DIR__ . '/Fixtures/foundation.csv');
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('form_definition');
        if ($connection->getDatabasePlatform() instanceof SQLitePlatform) {
            // The other systems check what a JSON column gets.
            $connection->executeStatement("UPDATE form_definition SET configuration = '{broken' WHERE uid = 7");
        }
        $this->prepareFiles();
        $fixture = [
            'environment' => $this->environment(),
            'inheritances' => array_map($this->inheritance(...), $this->inheritanceCases()),
            'metadata' => [],
            'keyOrder' => array_map($this->keyOrder(...), $this->keyOrderCases()),
            'configuration' => [],
            'users' => [],
            'storages' => [],
        ];
        foreach ([...array_map(static fn(array $case) => $case[0], iterator_to_array(FormDefinitionMetadataExtractorTest::extractReturnsMetadataDataProvider())), ...$this->metadataCases()] as $name => $definition) {
            $fixture['metadata'][$name] = ['definition' => $definition, 'metadata' => OracleValues::dump((new FormDefinitionMetadataExtractor())->extract($definition))];
        }
        foreach ($this->configurationCases() as $name => $case) {
            $fixture['configuration'][$name] = ['case' => OracleValues::dump($case)] + $this->configuration($case);
        }
        $this->collect([]);
        foreach ([0, 1, 2, 3, 4] as $user) {
            $fixture['users'][$user] = $this->user($user);
            foreach ($user === 0 ? ['frontend'] : ['backend', 'saving'] as $context) {
                $fixture['storages'][$user . ' ' . $context] = $this->storages($user, $context);
            }
        }
        $json = OracleValues::lines($fixture);
        $json = str_replace([Environment::getProjectPath(), rtrim(ORIGINAL_ROOT, '/')], ['/instance', '/repository'], $json);
        file_put_contents(__DIR__ . '/../tests/fixtures/foundation.json', $json);
        self::assertNotEmpty($fixture['storages']);
    }

    private function prepareFiles(): void
    {
        $configuration = static fn(string $path): string => '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sDEF"><language index="lDEF">'
            . '<field index="basePath"><value index="vDEF">' . $path . '</value></field><field index="pathType"><value index="vDEF">relative</value></field>'
            . '<field index="caseSensitive"><value index="vDEF">1</value></field></language></sheet></data></T3FlexForms>';
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_file_storage');
        foreach ([[1, 'fileadmin', 1], [2, 'hidden', 0]] as [$uid, $name, $isBrowsable]) {
            // Its creation fails once in a storage that cannot be browsed.
            GeneralUtility::mkdir_deep(Environment::getPublicPath() . '/' . $name . '/_processed_');
            $connection->insert('sys_file_storage', [
                'uid' => $uid, 'pid' => 0, 'tstamp' => 1700000000, 'crdate' => 1700000000, 'name' => $name, 'driver' => 'Local', 'configuration' => $configuration($name . '/'),
                'is_default' => 2 - $uid, 'is_browsable' => $isBrowsable, 'is_public' => 1, 'is_writable' => 1, 'is_online' => 1, 'auto_extract_metadata' => 0,
            ]);
        }
        $forms = ORIGINAL_ROOT . 'crates/form/oracle/Extensions/rust_oracle_form/Resources/Private/Forms/';
        foreach ([
            'fileadmin/form_definitions/upload.form.yaml' => "identifier: upload\ntype: Form\nlabel: A file\nrenderables:\n  -\n    identifier: a\n    type: '%env(\"HOME\")%'\n",
            'fileadmin/form_definitions/sub/contact.form.yaml' => file_get_contents($forms . 'Contact.form.yaml'),
            'fileadmin/form_definitions/broken.form.yaml' => "identifier: broken\ntype: Form\nkey:\n  yek\n kye\n",
            'fileadmin/form_definitions/scalar.form.yaml' => 'text',
            'fileadmin/form_definitions/plain.yaml' => "identifier: plain\ntype: Form\n",
            'fileadmin/form_definitions/note.txt' => 'text',
            'fileadmin/more/more.form.yaml' => "identifier: more\ntype: Form\nTYPO3: {CMS: {Form: {label: Namespace}}}\n",
            'fileadmin/other/other.form.yaml' => "identifier: other\ntype: Form\nlabel: In no allowed folder\n",
            'fileadmin/user_upload/visitor.form.yaml' => "identifier: visitor\ntype: Form\n",
            'hidden/hidden/hidden.form.yaml' => "identifier: hidden\ntype: Form\n",
        ] as $file => $content) {
            $file = Environment::getPublicPath() . '/' . $file;
            GeneralUtility::mkdir_deep(dirname($file));
            file_put_contents($file, $content);
            touch($file, 1700000000);
        }
    }

    private function environment(): array
    {
        $packages = [];
        foreach ($this->get(PackageManager::class)->getActivePackages() as $package) {
            $packages[] = [
                'key' => $package->getPackageKey(),
                'composerName' => $package->getValueFromComposerManifest('name'),
                'path' => $package->getPackagePath(),
                'realPath' => realpath($package->getPackagePath()) . '/',
            ];
        }
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_file');
        $rows = [];
        foreach (self::TABLES as $table) {
            $rows[$table] = $connection->executeQuery('SELECT * FROM ' . $table . ' ORDER BY ' . ($table === 'sys_refindex' ? 'hash' : 'uid'))->fetchAllAssociative();
        }
        $files = [];
        foreach (['fileadmin', 'hidden'] as $directory) {
            foreach (GeneralUtility::getAllFilesAndFoldersInPath([], Environment::getPublicPath() . '/' . $directory . '/') as $file) {
                $files[substr($file, strlen(Environment::getPublicPath()) + 1)] = file_get_contents($file);
            }
        }
        ksort($files);
        return [
            'packages' => $packages,
            'schema' => StoredSchema::statements($connection),
            'rows' => $rows,
            'files' => $files,
            'tca' => array_intersect_key($GLOBALS['TCA'], array_flip(self::TABLES)),
            'confVars' => [
                'SYS' => array_intersect_key($GLOBALS['TYPO3_CONF_VARS']['SYS'], array_flip(['encryptionKey', 'textfile_ext', 'mediafile_ext', 'miscfile_ext', 'FileInfo', 'UTF8filesystem'])),
                'BE' => array_intersect_key($GLOBALS['TYPO3_CONF_VARS']['BE'], array_flip(['fileDenyPattern', 'userHomePath', 'groupHomePath', 'userUploadDir'])),
            ],
        ];
    }

    /** Fills the collector as at the start of a request with these disabled sets. */
    private function collect(mixed $disabledSets): void
    {
        $GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS']['form']['disabledSets'] = $disabledSets;
        $collector = $this->get(FormYamlCollector::class);
        (new \ReflectionProperty($collector, 'configurations'))->setValue($collector, []);
        (new FormYamlCollectorConfigurator($this->get(PackageManager::class), new NullLogger()))->configure($collector);
        $this->get(CacheManager::class)->getCache('runtime')->flush();
    }

    private static function outcome(\Closure $run): array
    {
        try {
            return ['result' => $run()];
        } catch (\Throwable $e) {
            return OracleValues::exception($e);
        }
    }

    private function inheritance(array $configuration): array
    {
        return ['configuration' => OracleValues::dump($configuration)] + self::outcome(
            static fn() => OracleValues::dump(InheritancesResolverService::create($configuration)->getResolvedConfiguration())
        );
    }

    private function inheritanceCases(): array
    {
        $inherits = static fn(string ...$paths): array => ['__inheritances' => $paths];
        $size = ['width' => 1, 'more' => ['a' => 1, 'b' => 2]];
        return [
            // InheritancesResolverServiceTest
            'one part' => ['Form' => ['a' => $size, 'b' => $inherits('Form.a')]],
            'one part with another value' => ['Form' => ['a' => $size, 'b' => ['__inheritances' => [10 => 'Form.a'], 'width' => 2]]],
            'removed values' => ['Form' => ['a' => $size, 'b' => ['__inheritances' => [10 => 'Form.a'], 'width' => null, 'more' => ['a' => null]]]],
            'nested part' => ['Form' => ['a' => $size, 'b' => ['deep' => $inherits('Form.a')]]],
            'chain and two parts' => [
                'one' => ['x' => 1, 'y' => 1], 'two' => $inherits('one'), 'three' => ['z' => 3],
                'four' => ['__inheritances' => [10 => 'TYPO3.CMS.Form.one'], 'x' => 4],
                'five' => ['__inheritances' => [20 => 'TYPO3.CMS.Form.three', 10 => 'four'], 'x' => 5, 'y' => ['w' => 1], 'z' => ['__inheritances' => [10 => 'two'], 'y' => null]],
                'six' => $inherits('five'),
            ],
            'numeric keys' => ['finishers' => [1 => ['options' => [1 => ['table' => 't', 'e' => ['a' => 1]], 2 => ['__inheritances' => [10 => 'finishers.1.options.1'], 'e' => ['b' => 2]]]]]],
            'cycle on the same level' => ['a' => $inherits('TYPO3.CMS.Form.b'), 'b' => $inherits('TYPO3.CMS.Form.a')],
            'cycle with a gap' => ['a' => $inherits('b'), 'b' => $inherits('c'), 'c' => $inherits('d'), 'd' => $inherits('b')],
            'cycle on a higher level' => ['a' => ['x' => 1, 'y' => $inherits('m')], 'b' => $inherits('a') + ['y' => $inherits('m', 'n')], 'm' => ['v' => 1], 'n' => $inherits('b') + ['w' => 1]],
            // more
            'itself' => ['a' => $inherits('a')],
            'a missing part' => ['a' => $inherits('missing')],
            'a null' => ['a' => $inherits('b'), 'b' => null],
            'a text' => ['a' => $inherits('b.c'), 'b' => ['c' => 'text']],
            'an empty path' => ['a' => $inherits('')],
            'the vendor prefix only' => ['a' => $inherits('TYPO3.CMS.Form.')],
            'a number as path' => ['a' => ['__inheritances' => [5]]],
            'no list' => ['a' => ['__inheritances' => 'b', 'x' => 1], 'b' => ['y' => 1]],
            'null as operator' => ['a' => ['__inheritances' => null, 'x' => 1]],
            'an empty list' => ['a' => ['__inheritances' => [], 'x' => 1]],
            'an empty list alone' => ['a' => ['__inheritances' => []], 'b' => $inherits('a')],
            'at the top' => ['__inheritances' => ['b'], 'b' => ['x' => 1]],
            'quoted segments' => ['a' => ['b.c' => ['x' => 1]], 'd' => $inherits('a."b.c"')],
            'the same part twice' => ['a' => $inherits('b', 'b'), 'b' => ['x' => 1]],
            'the same inheriting part twice' => ['a' => $inherits('b', 'b'), 'b' => $inherits('c'), 'c' => ['x' => 1]],
            'a path that starts alike' => ['ab' => $inherits('b'), 'b' => $inherits('a'), 'a' => ['x' => 1]],
            'a diamond' => ['a' => $inherits('b', 'c'), 'b' => $inherits('d') + ['b' => 1], 'c' => $inherits('d') + ['c' => 1], 'd' => ['x' => 1]],
        ];
    }

    private function metadataCases(): array
    {
        return [
            'empty' => '',
            'zero' => "identifier: 0\ntype: Form",
            'a boolean and a float' => "identifier: true\nlabel: 1.50\ntype: false\n",
            'a date' => "identifier: 2024-01-01\ntype: Form\n",
            'twice' => "identifier: a\nidentifier: b\n",
            'twice with an array' => "identifier: a\nidentifier: [b]\n",
            'a tab' => "identifier: a\n\tb\ntype: Form\n",
            'a space before the colon' => "identifier : a\ntype: Form\n",
            'quoted keys' => "'identifier': a\ntype: Form\n",
            'no value' => "identifier:\ntype: Form\n",
            'no space' => "identifier:a\ntype: Form\n",
            'a json line' => "{identifier: a, type: Form}\n",
            'a list below' => "identifier: a\n- b\ntype: Form\n",
            'an anchor' => "identifier: &x a\nlabel: *x\n",
            'umlauts' => "identifier: ä\nlabel: \"\\u00fc\"\n",
        ];
    }

    private function keyOrder(array $definition): array
    {
        $preserver = new JsonObjectKeyOrderPreserver();
        return [
            'definition' => OracleValues::dump($definition),
            'protected' => OracleValues::dump($preserver->protect($definition)),
            'restored' => OracleValues::dump($preserver->restore($definition)),
            'both' => OracleValues::dump($preserver->restore($preserver->protect($definition))),
        ];
    }

    private function keyOrderCases(): array
    {
        $options = ['b' => 'B', 10 => 'ten', 'a' => 'A'];
        $protected = static fn(mixed $order, mixed $values): array => ['options' => ['__jsonKeyOrderProtected' => true, 'order' => $order, 'values' => $values]];
        return [
            'options' => ['properties' => ['options' => $options]],
            'a list' => ['options' => ['x', 'y']],
            'empty' => ['options' => []],
            'options in a list' => ['options' => [['options' => $options]]],
            'options in options' => ['options' => ['options' => $options]],
            'renderables and variants' => ['renderables' => [['properties' => ['options' => $options], 'variants' => [['properties' => ['options' => $options]]]]]],
            'another order' => $protected(['b', '10', 'a'], ['a' => 'A', 'b' => 'B', 10 => 'ten']),
            'more and less values' => $protected(['x', 'a'], ['c' => 'C', 'a' => null]),
            'no order' => $protected(null, ['a' => 1]),
            'the marker as text' => ['options' => ['__jsonKeyOrderProtected' => 'true', 'order' => ['a'], 'values' => ['a' => 1]]],
            'the marker elsewhere' => ['other' => ['__jsonKeyOrderProtected' => true, 'order' => ['a'], 'values' => ['a' => 1]]],
        ];
    }

    private function configurationCases(): array
    {
        $files = static fn(string ...$names): array => ['typoscript' => ['yamlConfigurations' => array_map(static fn(string $name): string => str_contains($name, ':') ? $name : self::FIXTURES . $name, $names)]];
        return [
            'all sets' => ['full' => true],
            'all sets in the backend' => ['frontend' => false],
            'a disabled set' => ['disabledSets' => ['rust-oracle/disabled']],
            'disabled sets that are none' => ['disabledSets' => ['Disabled', '', 'RUST-ORACLE/base', 0]],
            'a disabled set as text' => ['disabledSets' => 'rust-oracle/inheritance'],
            'the base set disabled' => ['disabledSets' => ['typo3/form-base', 'rust-oracle/inheritance']],
            'a file' => $files('OverruleNonArrayValuesOverArrayValues1.yaml', 'OverruleNonArrayValuesOverArrayValues2.yaml'),
            'files with the vendor namespace' => $files('ConfigurationWithVendorNamespacePrefix1.yaml', 'ConfigurationWithoutVendorNamespacePrefix1.yaml', 'ConfigurationWithVendorNamespacePrefix2.yaml'),
            'files by number' => ['typoscript' => ['yamlConfigurations' => [20 => self::FIXTURES . 'OverruleNonArrayValuesOverArrayValues1.yaml', 10 => self::FIXTURES . 'OverruleNonArrayValuesOverArrayValues2.yaml']]],
            'a file of a set and a file twice' => $files('EXT:rust_oracle_form/Configuration/Form/Base/config.yaml', 'ConfigurationWithVendorNamespacePrefix1.yaml', 'ConfigurationWithVendorNamespacePrefix1.yaml'),
            'a broken file' => $files('Invalid.yaml'),
            'a file with only comments' => $files('Header.yaml'),
            'a missing file' => $files('EXT:form/Resources/Forms/_example.yaml'),
            'a file outside of the instance' => $files('EXT:form/../../../etc/passwd'),
            'an unknown extension' => $files('EXT:unknown_extension/config.yaml'),
            'overrides' => ['typoscript' => ['yamlSettingsOverrides' => ['persistenceManager' => ['allowSaveToExtensionPaths' => '1', 'allowedFileMounts' => ['10' => '__UNSET', '99' => '1:/other/'], 'sortByKeys' => 'text'], 'prototypes' => ['oracle' => ['texts' => ['10' => '', 'new' => 'true']]]]]],
            'overrides in the backend' => ['frontend' => false, 'typoscript' => ['yamlSettingsOverrides' => ['prototypes' => ['oracle' => ['texts' => ['10' => ['_typoScriptNodeValue' => 'TEXT', 'value' => 'not rendered']]]]]]],
            'overrides with content objects' => ['typoscript' => ['yamlSettingsOverrides' => ['prototypes' => ['oracle' => ['imported' => ['_typoScriptNodeValue' => 'TEXT', 'value' => 'rendered'], 'added' => ['a' => ['b' => ['_typoScriptNodeValue' => 'TEXT', 'value' => 'deep'], 'c' => 'plain'], '5' => ['_typoScriptNodeValue' => 'TEXT', 'value' => 'number']]]]]]],
            'overrides without request' => ['request' => false, 'typoscript' => ['yamlSettingsOverrides' => ['prototypes' => ['oracle' => ['imported' => 'x']]]]],
            'empty overrides' => ['typoscript' => ['yamlSettingsOverrides' => [], 'yamlConfigurations' => []]],
            'site settings' => ['site' => ['form.templates.templateRootPath' => 'EXT:a/', 'form.templates.partialRootPath' => 'EXT:b/', 'form.templates.layoutRootPath' => 'EXT:c/', 'form.translation.translationFile' => 'EXT:d/x.xlf']],
            'one site setting' => ['site' => ['form.templates.templateRootPath' => '', 'form.translation.translationFile' => '0']],
            'site settings below overrides' => ['site' => ['form.templates.templateRootPath' => 'EXT:a/'], 'typoscript' => ['yamlSettingsOverrides' => ['prototypes' => ['standard' => ['formElementsDefinition' => ['Form' => ['renderingOptions' => ['templateRootPaths' => ['20' => 'EXT:typoscript/']]]]]]]]],
        ];
    }

    private function frontendRequest(array $case = []): ServerRequest
    {
        $typoScript = new FrontendTypoScript(new RootNode(), [], [], []);
        $typoScript->setSetupArray([]);
        $typoScript->setConfigArray([]);
        $page = new PageInformation();
        $page->setPageRecord(['uid' => 1, 'title' => 'Root']);
        $site = new Site('oracle', 1, ['base' => '/'], isset($case['site']) ? SiteSettings::createFromSettingsTree(ArrayUtility::unflatten($case['site'])) : null);
        return (new ServerRequest('https://example.com/'))
            ->withAttribute('applicationType', SystemEnvironmentBuilder::REQUESTTYPE_FE)
            ->withAttribute('frontend.typoscript', $typoScript)
            ->withAttribute('frontend.page.information', $page)
            ->withAttribute('site', $site);
    }

    /** The configuration by its hash and the parts the sets of the oracle change. */
    private function configuration(array $case): array
    {
        $this->collect($case['disabledSets'] ?? []);
        $GLOBALS['TYPO3_REQUEST'] = $request = $this->frontendRequest($case);
        $isFrontend = $case['frontend'] ?? true;
        return self::outcome(function () use ($case, $isFrontend, $request): array {
            $settings = $this->get(ConfigurationManagerInterface::class)
                ->getYamlConfiguration($case['typoscript'] ?? [], $isFrontend, $isFrontend && ($case['request'] ?? true) ? $request : null);
            $parts = [];
            foreach (['persistenceManager', 'mixins', 'klaus01', 'Form', 'key05'] as $key) {
                if (isset($settings[$key])) {
                    $parts[$key] = $settings[$key];
                }
            }
            foreach (array_diff_key($settings['prototypes'], ['standard' => true]) as $name => $prototype) {
                $parts['prototypes'][$name] = $prototype;
            }
            $parts['renderingOptions'] = $settings['prototypes']['standard']['formElementsDefinition']['Form']['renderingOptions'] ?? null;
            return [
                'sha1' => sha1(serialize($settings)),
                'parts' => OracleValues::dump($parts),
            ] + (isset($case['full']) ? ['settings' => OracleValues::dump($settings)] : []);
        });
    }

    private function logIn(int $user): ?BackendUserAuthentication
    {
        unset($GLOBALS['BE_USER'], $GLOBALS['LANG']);
        $GLOBALS['TYPO3_REQUEST'] = $user === 0
            ? $this->frontendRequest()
            : (new ServerRequest('https://example.com/typo3/'))->withAttribute('applicationType', SystemEnvironmentBuilder::REQUESTTYPE_BE);
        $this->get(ExtbaseConfigurationManagerInterface::class)->setRequest($GLOBALS['TYPO3_REQUEST']);
        $this->get(StorageRepository::class)->flush();
        if ($user === 0) {
            return null;
        }
        $backendUser = $this->setUpBackendUser($user);
        $GLOBALS['LANG'] = $this->get(LanguageServiceFactory::class)->createFromUserPreferences($backendUser);
        return $backendUser;
    }

    private function user(int $uid): array
    {
        $user = $this->logIn($uid);
        if ($user === null) {
            return [];
        }
        return [
            'user' => $user->user,
            'groupData' => $user->groupData,
            'groups' => $user->userGroupsUID,
            'workspace' => $user->workspace,
            'filePermissions' => $user->getFilePermissions(),
        ];
    }

    /** The adapters with the files of extensions by name instead of the order of the file system. */
    private function storageAdapterFactory(): StorageAdapterFactory
    {
        $adapters = $this->get(StorageAdapterFactory::class)->getAllAdapters();
        foreach ($adapters as $index => $adapter) {
            if ($adapter instanceof ExtensionStorageAdapter) {
                $property = static fn(string $name): mixed => (new \ReflectionProperty(ExtensionStorageAdapter::class, $name))->getValue($adapter);
                $adapters[$index] = new class ($property('yamlSource'), $property('resourceFactory'), $property('storageConfiguration'), $property('runtimeCache'), $property('metadataExtractor')) extends ExtensionStorageAdapter {
                    protected function retrieveYamlFilesFromExtensionFolders(): array
                    {
                        $files = parent::retrieveYamlFilesFromExtensionFolders();
                        sort($files);
                        return $files;
                    }
                };
            }
        }
        return new StorageAdapterFactory($adapters);
    }

    private function storages(int $user, string $context): array
    {
        $this->logIn($user);
        $this->collect($context === 'saving' ? [] : ['rust-oracle/saving']);
        $factory = $this->storageAdapterFactory();
        $runtimeCache = $this->get(CacheManager::class)->getCache('runtime');
        $manager = new FormPersistenceManager($factory, $runtimeCache, $this->get(EventDispatcherInterface::class), $this->get(TypoScriptService::class), $this->get(DatabaseService::class));
        $outcome = static fn(\Closure $run): array => self::outcome(static fn() => OracleValues::dump($run()));
        $recording = ['identifiers' => [], 'locations' => [], 'formIdentifiers' => [], 'lists' => []];
        foreach ([
            '', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '10', '999', '-1', '01', '1.0', ' 1', 'NEW1', 'NEWS:/x.form.yaml', 'contact', 'contact.form.yaml', '/etc/passwd', '../x.form.yaml',
            self::FORMS . 'Contact.form.yaml', self::FORMS . 'Another.form.yaml', self::FORMS . 'NoForm.form.yaml', self::FORMS . 'Plain.yaml', self::FORMS . 'Text.form.txt', self::FORMS . 'Broken.form.yaml',
            self::FORMS . 'Number.form.yaml', self::FORMS . 'Scalar.form.yaml', self::FORMS . 'Missing.form.yaml', self::FORMS . 'Nested/Nested.form.yaml', self::FORMS . '../Other/Outside.form.yaml',
            self::FORMS . '/Contact.form.yaml', self::FORMS . './Contact.form.yaml', 'EXT:rust_oracle_form/Resources/Private/Other/Outside.form.yaml', 'EXT:unknown_extension/Forms/a.form.yaml', 'ext:rust_oracle_form/Resources/Private/Forms/Contact.form.yaml',
            'EXT:form/Configuration/Form/Base/config.yaml', 'EXT:', '1:/form_definitions/upload.form.yaml', '1:/form_definitions/sub/contact.form.yaml', '1:/form_definitions/broken.form.yaml',
            '1:/form_definitions/scalar.form.yaml', '1:/form_definitions/plain.yaml', '1:/form_definitions/note.txt', '1:/form_definitions/missing.form.yaml', '1:/form_definitions/', '1:/more/more.form.yaml',
            '1:/other/other.form.yaml', '1:/user_upload/visitor.form.yaml', '1:/form_definitions/../other/other.form.yaml', '1:form_definitions/upload.form.yaml', '2:/hidden/hidden.form.yaml', '9:/x.form.yaml',
            '0:/fileadmin/form_definitions/upload.form.yaml', '1:', ':x', 'file:1', 't3://file?uid=1', 'https://example.com/a.form.yaml',
        ] as $identifier) {
            // Without it the first answer is that of the second call, too.
            $runtimeCache->flush();
            $load = $outcome(static fn() => $manager->load($identifier));
            $runtimeCache->flush();
            $recording['identifiers'][$identifier] = [
                'load' => $load,
                'loadWithRequest' => $outcome(static fn() => $manager->load($identifier, ['formDefinitionOverrides' => ['stored' => ['label' => 'Changed', 'renderables' => ['0' => ['type' => '__UNSET', 'label' => ['_typoScriptNodeValue' => 'TEXT', 'value' => 'rendered']]]], 'upload' => []]], $user === 0 ? $GLOBALS['TYPO3_REQUEST'] : null)),
                'isAllowed' => $outcome(static fn() => $manager->isAllowedPersistenceIdentifier($identifier)),
                'exists' => empty($identifier) ? null : $outcome(static fn() => $factory->getAdapterForIdentifier($identifier)->exists(new FormIdentifier($identifier))),
            ];
        }
        foreach ([
            '', '0', '1', '-1', self::FORMS, rtrim(self::FORMS, '/'), self::FORMS . '/', self::FORMS . 'Nested/', 'EXT:rust_oracle_form/Resources/Private/', 'EXT:rust_oracle_form/Resources/Private/Missing/',
            '1:/form_definitions/', '1:/form_definitions', '1:/form_definitions/sub/', '1:/more/', '1:/', '1:/user_upload/created/', '1:/other/', '2:/hidden/', '9:/', 'fileadmin/',
        ] as $location) {
            $recording['locations'][$location] = $outcome(static fn() => $manager->isAllowedStorageLocation($location));
        }
        foreach (['stored', 'deleted', 'contact', 'nested', 'plain', 'upload', 'more', 'other', 'page', '12', ''] as $identifier) {
            $recording['formIdentifiers'][$identifier] = array_map(
                static fn($adapter) => $outcome(static fn() => $adapter->existsByFormIdentifier($identifier)),
                $factory->getAllAdapters()
            );
        }
        foreach ([
            [], ['orderDirection' => 'desc'], ['orderField' => 'identifier'], ['orderField' => 'persistenceIdentifier', 'orderDirection' => 'desc'], ['orderField' => 'storageLocation'], ['orderField' => 'duplicateIdentifier', 'orderDirection' => 'desc'],
            ['orderField' => 'referenceCount', 'orderDirection' => 'desc'], ['orderField' => 'prototypeName'], ['orderField' => 'fileUid'], ['searchTerm' => 'CONTACT'], ['searchTerm' => '100%'], ['searchTerm' => '_'], ['searchTerm' => 'standard'], ['searchTerm' => '0'], ['searchTerm' => 'form_def'], ['limit' => 2], ['limit' => 0], ['limit' => -1],
        ] as $criteria) {
            $recording['lists'][] = [
                'criteria' => (object)$criteria,
                'forms' => $outcome(static function () use ($manager, $criteria): array {
                    $forms = array_map(static fn(FormMetadata $form): array => $form->toArray(), $manager->listForms([], SearchCriteria::fromArray($criteria)));
                    return $forms;
                }),
            ];
        }
        $recording['hasForms'] = $outcome(static fn() => $manager->hasForms([]));
        $recording['adapters'] = $outcome(static fn() => $manager->getAccessibleStorageAdapters());
        $recording['options'] = array_map(static fn($adapter) => $outcome(static fn() => $adapter->getFormManagerOptions()), $factory->getAllAdapters());
        return $recording;
    }
}
