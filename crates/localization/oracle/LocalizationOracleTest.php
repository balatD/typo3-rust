<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Localization;

use PHPUnit\Framework\Attributes\Test;
use Psr\Http\Message\ServerRequestInterface;
use TYPO3\CMS\Core\Authentication\BackendUserAuthentication;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Core\SystemEnvironmentBuilder;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Localization\LabelFileResolver;
use TYPO3\CMS\Core\Localization\Loader\XliffLoader;
use TYPO3\CMS\Core\Localization\LanguageService;
use TYPO3\CMS\Core\Localization\LanguageServiceFactory;
use TYPO3\CMS\Core\Localization\Locale;
use TYPO3\CMS\Core\Localization\Locales;
use TYPO3\CMS\Core\Localization\TranslationDomainMapper;
use TYPO3\CMS\Core\Localization\TranslationDomainResolver;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\TypoScript\AST\Node\RootNode;
use TYPO3\CMS\Core\TypoScript\FrontendTypoScript;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Extbase\Mvc\ExtbaseRequestParameters;
use TYPO3\CMS\Extbase\Mvc\Request as ExtbaseRequest;
use TYPO3\CMS\Extbase\Utility\LocalizationUtility;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records label lookups for the Rust port: LocalizationFactory::getParsedData(), LanguageService
 * (sL(), translate(), label(), translateLabel(), overrides), LocalizationUtility::translate(),
 * TranslationDomainMapper and LabelFileResolver. Each scenario starts with fresh caches, a fresh
 * Symfony translator and its own TYPO3_CONF_VARS, and runs its steps in order on one instance.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/localization/oracle/LocalizationOracleTest.php
 */
final class LocalizationOracleTest extends FunctionalTestCase
{
    protected bool $initializeDatabase = false;

    protected array $coreExtensionsToLoad = [
        'install', 'felogin', 'form', 'seo', 'indexed_search', 'dashboard', 'scheduler', 'workspaces', 'beuser', 'belog',
        'lowlevel', 'filelist', 'info', 'tstemplate', 'recycler', 'linkvalidator', 'impexp', 'filemetadata', 'adminpanel',
        'extensionmanager', 'redirects', 'reactions', 'webhooks', 'fluid_styled_content', 'viewpage', 'opendocs',
        'theme_camino', 'sys_note',
    ];

    protected array $testExtensionsToLoad = [
        'typo3/sysext/core/Tests/Functional/Fixtures/Extensions/test_localization',
        'typo3/sysext/core/Tests/Functional/Fixtures/Extensions/test_translation_domain',
        'typo3/sysext/core/Tests/Functional/Fixtures/Extensions/test_label_alias',
        'typo3/sysext/extbase/Tests/Functional/Fixtures/Extensions/label_test',
        'typo3/sysext/fluid/Tests/Functional/Fixtures/Extensions/test_translate',
        'crates/localization/oracle/Extensions/rust_oracle_localization',
    ];

    private const OWN = 'EXT:rust_oracle_localization/Resources/Private/Language/';
    private const TL = 'EXT:test_localization/Resources/Private/Language/';

    private array $diagnostics = [];

    protected function setUp(): void
    {
        parent::setUp();
        $this->copyDirectory(__DIR__ . '/L10n', Environment::getLabelsPath());
    }

    private function copyDirectory(string $source, string $target): void
    {
        if (!is_dir($target)) {
            mkdir($target, 0777, true);
        }
        foreach (scandir($source) as $entry) {
            if ($entry === '.' || $entry === '..') {
                continue;
            }
            is_dir($source . '/' . $entry)
                ? $this->copyDirectory($source . '/' . $entry, $target . '/' . $entry)
                : copy($source . '/' . $entry, $target . '/' . $entry);
        }
    }

    #[Test]
    public function record(): void
    {
        unset($GLOBALS['TYPO3_REQUEST'], $GLOBALS['BE_USER']);
        $errorReporting = error_reporting(E_ALL);
        $scenarios = [];
        foreach ($this->scenarios() as $name => $scenario) {
            $scenarios[] = $this->runScenario($name, $scenario);
        }
        error_reporting($errorReporting);
        $json = json_encode(
            ['environment' => $this->environment(), 'scenarios' => $scenarios],
            JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_INVALID_UTF8_SUBSTITUTE | JSON_THROW_ON_ERROR
        );
        $root = rtrim(ORIGINAL_ROOT, '/');
        $json = str_replace([Environment::getProjectPath(), $root], ['/instance', '/repository'], $json);
        file_put_contents(__DIR__ . '/../tests/fixtures/functional-oracle.json', $json . "\n");
        self::assertNotEmpty($scenarios);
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
        return [
            'projectPath' => Environment::getProjectPath(),
            'publicPath' => Environment::getPublicPath(),
            'labelsPath' => Environment::getLabelsPath(),
            'packages' => $packages,
        ];
    }

    private function runScenario(string $name, array $scenario): array
    {
        $configuration = $scenario['configuration'] ?? [];
        $GLOBALS['TYPO3_CONF_VARS']['LANG']['resourceOverrides'] = $configuration['resourceOverrides'] ?? [];
        $GLOBALS['TYPO3_CONF_VARS']['LANG']['requireApprovedLocalizations'] = $configuration['requireApprovedLocalizations'] ?? true;
        $GLOBALS['TYPO3_CONF_VARS']['LANG']['availableLocales'] = $configuration['availableLocales'] ?? [];
        if (array_key_exists('formatPriority', $configuration)) {
            $GLOBALS['TYPO3_CONF_VARS']['LANG']['format']['priority'] = $configuration['formatPriority'];
        } else {
            $GLOBALS['TYPO3_CONF_VARS']['LANG']['format']['priority'] = 'xlf';
        }
        $GLOBALS['TYPO3_CONF_VARS']['SYS']['localization']['locales'] = [
            'user' => $configuration['userLocales'] ?? [],
            'dependencies' => $configuration['localeDependencies'] ?? [],
        ];
        $cacheManager = $this->get(CacheManager::class);
        $cacheManager->getCache('l10n')->flush();
        $cacheManager->getCache('runtime')->flush();
        $languageServiceFactory = $this->get(LanguageServiceFactory::class);
        $factory = (fn() => $this->localizationFactory)->call($languageServiceFactory);
        $translator = (fn() => $this->translator)->call($factory);
        (function (): void {
            $this->catalogues = [];
            $this->resources = [];
        })->call($translator);
        $translator->setFallbackLocales(['default']);
        $fresh = new Locales();
        foreach ([(fn() => $this->locales)->call($languageServiceFactory), GeneralUtility::makeInstance(Locales::class)] as $locales) {
            (function () use ($fresh): void {
                $this->languages = $fresh->languages;
                $this->localeDependencies = $fresh->localeDependencies;
            })->call($locales);
        }

        $services = [];
        $steps = [];
        foreach ($scenario['steps'] as $step) {
            $steps[] = $this->runStep($step, $services, $factory);
        }
        return [
            'name' => $name,
            'configuration' => [
                'resourceOverrides' => self::pairs($configuration['resourceOverrides'] ?? []),
                'requireApprovedLocalizations' => $configuration['requireApprovedLocalizations'] ?? true,
                'availableLocales' => $configuration['availableLocales'] ?? [],
                'formatPriority' => $GLOBALS['TYPO3_CONF_VARS']['LANG']['format']['priority'],
                'userLocales' => self::pairs($configuration['userLocales'] ?? []),
                'localeDependencies' => self::pairs($configuration['localeDependencies'] ?? []),
            ],
            'steps' => $steps,
        ];
    }

    private function runStep(array $step, array &$services, object $factory): array
    {
        $this->diagnostics = [];
        set_error_handler(function (int $level, string $message): bool {
            if (!(error_reporting() & $level) || $level === E_DEPRECATED) {
                return true;
            }
            $this->diagnostics[] = [$level === E_USER_DEPRECATED ? 'Deprecated' : 'Warning', $message];
            return true;
        });
        $record = $step;
        foreach (['labels', 'typoscript', 'input'] as $key) {
            if (isset($record[$key]) && is_array($record[$key])) {
                $record[$key] = self::pairs($record[$key]);
            }
        }
        try {
            $record['result'] = $this->execute($step, $services, $factory);
        } catch (\Throwable $e) {
            $record['error'] = ['class' => $e::class, 'code' => $e->getCode()];
        } finally {
            restore_error_handler();
        }
        $record['diagnostics'] = $this->diagnostics;
        return $record;
    }

    private static function locale(mixed $spec): Locale|string|null
    {
        if (is_array($spec)) {
            return new Locale($spec['name'], $spec['dependencies'] ?? null);
        }
        return $spec;
    }

    private function service(array $step, array &$services): LanguageService
    {
        if (isset($step['use'], $services[$step['use']])) {
            return $services[$step['use']];
        }
        $spec = $step['service'] ?? 'default';
        $factory = $this->get(LanguageServiceFactory::class);
        if (is_array($spec) && array_key_exists('user', $spec)) {
            $user = new BackendUserAuthentication();
            $user->user = ['lang' => $spec['user']];
            $service = $factory->createFromUserPreferences($user);
        } else {
            $service = $factory->create(self::locale($spec));
        }
        if (isset($step['use'])) {
            $services[$step['use']] = $service;
        }
        return $service;
    }

    private function execute(array $step, array &$services, object $factory): mixed
    {
        $mapper = $this->get(TranslationDomainMapper::class);
        $resolver = $this->get(LabelFileResolver::class);
        return match ($step['op']) {
            'parsedData' => self::pairs($factory->getParsedData($step['file'], self::locale($step['locale'] ?? null), $step['renew'] ?? false)),
            'sL' => $this->service($step, $services)->sL($step['input']),
            'translate' => $this->service($step, $services)->translate($step['id'], $step['domain'], $step['arguments'] ?? [], $step['default'] ?? null),
            'label' => $this->service($step, $services)->label($step['reference'], $step['arguments'] ?? [], $step['default'] ?? null),
            'translateLabel' => $this->service($step, $services)->translateLabel($step['input'], $step['fallback']),
            'labelsFromResource' => self::pairs($this->service($step, $services)->getLabelsFromResource($step['file'])),
            'overrideLabels' => $this->service($step, $services)->overrideLabels($step['file'], $step['labels']),
            'createService' => (function () use ($step, &$services): array {
                $service = $this->service($step, $services);
                return ['lang' => $service->lang, 'name' => $service->getLocale()?->getName(), 'dependencies' => array_values($service->getLocale()?->getDependencies() ?? [])];
            })(),
            'utility' => LocalizationUtility::translate(
                $step['key'],
                $step['extensionName'] ?? null,
                $step['arguments'] ?? null,
                self::locale($step['languageKey'] ?? 'default'),
                $this->request($step),
            ),
            'mapDomain' => $mapper->mapDomainToFileName($step['domain']),
            'isLabelReference' => $mapper->isLabelReference($step['value']),
            'findDomains' => self::pairs($mapper->findLabelResourcesInPackage($step['package'])),
            'findDomainsByLocale' => self::pairs($mapper->findLabelResourcesInPackageGroupedByLocale($step['package'])),
            'allLabelFiles' => self::pairs($resolver->getAllLabelFilesOfPackage($step['package'])),
            'resolveFile' => $resolver->resolveFileReference($step['file'], $step['locale']),
            'overrides' => array_values($resolver->getOverrideFilePaths($step['file'], $step['locale'])),
        };
    }

    private function request(array $step): ?ServerRequestInterface
    {
        if (!array_key_exists('typoscript', $step)) {
            return null;
        }
        $request = (new ServerRequest())->withAttribute('applicationType', SystemEnvironmentBuilder::REQUESTTYPE_FE);
        if ($step['typoscript'] !== null) {
            $typoScript = new FrontendTypoScript(new RootNode(), [], [], []);
            $typoScript->setSetupArray($step['typoscript']);
            $request = $request->withAttribute('frontend.typoscript', $typoScript);
        }
        if (isset($step['pluginName'])) {
            $request = new ExtbaseRequest($request->withAttribute('extbase', (new ExtbaseRequestParameters())->setPluginName($step['pluginName'])));
        }
        return $request;
    }

    private static function pairs(mixed $value): mixed
    {
        if (!is_array($value)) {
            return $value;
        }
        $pairs = [];
        foreach ($value as $key => $item) {
            $pairs[] = [$key, self::pairs($item)];
        }
        return $pairs;
    }

    /**
     * The default label files below a package path: label file references without locale prefix.
     */
    private function labelFiles(string $extensionKey): array
    {
        $packagePath = $this->get(PackageManager::class)->getPackage($extensionKey)->getPackagePath();
        $resolver = new TranslationDomainResolver();
        $files = [];
        foreach (['Resources/Private/Language', 'Configuration/Sets'] as $directory) {
            if (!is_dir($packagePath . $directory)) {
                continue;
            }
            $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($packagePath . $directory, \FilesystemIterator::SKIP_DOTS));
            foreach ($iterator as $file) {
                if ($file->getExtension() === 'xlf' && $resolver->getLocaleFromLanguageFile($file->getFilename()) === null) {
                    $files[] = 'EXT:' . $extensionKey . '/' . substr($file->getPathname(), strlen($packagePath));
                }
            }
        }
        sort($files, SORT_STRING);
        return $files;
    }

    private function ids(string $file): array
    {
        $path = GeneralUtility::getFileAbsFileName($file);
        if (!is_file($path)) {
            return [];
        }
        return array_map('strval', array_keys((new XliffLoader())->load($path, 'en', 'oracle')->all('oracle')));
    }

    private function scenarios(): \Generator
    {
        yield from $this->upstreamScenarios();
        yield from $this->ownScenarios();
        yield from $this->utilityScenarios();
        yield from $this->domainScenarios();
        yield from $this->corpusScenarios();
    }

    private function upstreamScenarios(): \Generator
    {
        $steps = [];
        foreach (['Edit content', '  Edit content', 'Edit content   ', '    Edit    content    ', 'You can use LLL: to ...', 'LLL: can be used to ...',
            'LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.editcontent', '    LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.editcontent',
            'LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.editcontent    ', 'LLL:    EXT:    core/Resources/Private/Language/locallang_core.xlf:cm.editcontent',
            '    LLL:    EXT:    core/Resources/Private/Language/locallang_core.xlf:cm.editcontent    ', 'a.b:c', '', 'LLL:', 'LLL:EXT:', 'EXT:core/Resources/Private/Language/locallang_core.xlf:cm.editcontent',
            'core.core:cm.editcontent', 'LLL:core.core:cm.editcontent', 'core.common:about', 'core.common:nonexistent', 'Hello: world', 'LLL:Hello: world'] as $input) {
            $steps[] = ['op' => 'sL', 'service' => 'en', 'input' => $input];
        }
        foreach (['en', 'fr', 'de', 'fr-CA', 'default', 'fr_CA', 'de-DE'] as $locale) {
            foreach ([self::TL . 'locallang.xlf', self::TL . 'default-with-targets/locallang.xlf'] as $file) {
                foreach (['label1', 'label2', 'label3', 'label4', 'label5', 'deprecated_label', 'label4.x-unused', 'missing'] as $label) {
                    $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'LLL:' . $file . ':' . $label];
                }
            }
            foreach (['expiration_date', 'label1', 'label4.x-unused', 'label5', 'missing'] as $label) {
                $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'LLL:' . self::TL . 'messages_2.xlf:' . $label];
                $steps[] = ['op' => 'translate', 'service' => $locale, 'id' => $label, 'domain' => 'test_localization.messages_2'];
            }
            foreach (['deprecated_label', 'label4.x-unused', 'label5', 'label1'] as $label) {
                $steps[] = ['op' => 'translate', 'service' => $locale, 'id' => $label, 'domain' => 'test_localization.messages'];
            }
            $steps[] = ['op' => 'translate', 'service' => $locale, 'id' => 'sprintf_style', 'domain' => self::TL . 'locallang_icu.xlf', 'arguments' => [42]];
            $steps[] = ['op' => 'translate', 'service' => $locale, 'id' => 'sprintf_style', 'domain' => 'test_localization.icu', 'arguments' => [42]];
        }
        $steps[] = ['op' => 'sL', 'service' => 'default', 'input' => 'test_translation_domain.messages:test.message'];
        $steps[] = ['op' => 'translate', 'service' => 'default', 'id' => 'nonexistent_label', 'domain' => self::TL . 'locallang.xlf'];
        $steps[] = ['op' => 'translate', 'service' => 'default', 'id' => 'nonexistent_label', 'domain' => self::TL . 'locallang.xlf', 'default' => 'My fallback'];
        $steps[] = ['op' => 'translate', 'service' => 'default', 'id' => 'label1', 'domain' => self::TL . 'locallang.xlf', 'default' => 'Fallback'];
        $steps[] = ['op' => 'translate', 'service' => 'default', 'id' => 'label1', 'domain' => 'test_localization.messages'];
        $steps[] = ['op' => 'createService', 'service' => ['name' => 'fr-CA']];
        $steps[] = ['op' => 'translate', 'service' => ['name' => 'fr-CA'], 'id' => 'label1', 'domain' => 'test_localization.messages'];
        $steps[] = ['op' => 'createService', 'service' => ['name' => 'de-AT', 'dependencies' => ['fr']]];
        $steps[] = ['op' => 'translate', 'service' => ['name' => 'de-AT', 'dependencies' => ['fr']], 'id' => 'label1', 'domain' => 'test_localization.messages'];
        foreach (['LLL:' . self::TL . 'locallang.xlf:label1', self::TL . 'locallang.xlf:label1', 'test_localization.messages:label1', 'LLL:' . self::TL . 'locallang.xlf:nonexistent', '', '   ', 'no-colon-here', 'LLL:test_localization.messages:label1'] as $reference) {
            foreach (['default', 'fr'] as $locale) {
                $steps[] = ['op' => 'label', 'service' => $locale, 'reference' => $reference];
                $steps[] = ['op' => 'label', 'service' => $locale, 'reference' => $reference, 'default' => 'Fallback'];
            }
        }
        $steps[] = ['op' => 'label', 'service' => 'default', 'reference' => 'LLL:' . self::TL . 'locallang_icu.xlf:sprintf_style', 'arguments' => [42]];
        $steps[] = ['op' => 'label', 'service' => 'default', 'reference' => 'test_localization.icu:sprintf_style', 'arguments' => [42]];
        yield 'upstream language service' => ['steps' => $steps];

        $overrideScenarios = [
            'upstream overrides' => [
                self::TL . 'locallang.xlf' => [self::TL . 'locallang_override.xlf'],
                'de' => [self::TL . 'locallang.xlf' => [self::TL . 'de.locallang_override.xlf']],
                'fr' => [self::TL . 'locallang.xlf' => [self::TL . 'fr.locallang_override.xlf']],
            ],
            'upstream overrides without targets' => [
                self::TL . 'locallang.xlf' => [self::TL . 'override-without-targets/locallang_override.xlf'],
                'de' => [self::TL . 'locallang.xlf' => [self::TL . 'de.locallang_override.xlf']],
                'fr' => [self::TL . 'locallang.xlf' => [self::TL . 'fr.locallang_override.xlf']],
            ],
            'upstream domain overrides' => [
                'test_localization.messages' => [self::TL . 'locallang_override.xlf'],
                'de' => ['test_localization.messages' => [self::TL . 'de.locallang_override.xlf']],
                'fr' => ['test_localization.messages' => [self::TL . 'fr.locallang_override.xlf']],
            ],
        ];
        foreach ($overrideScenarios as $name => $overrides) {
            $steps = [];
            foreach (['en', 'fr', 'de', 'default', 'fr-CA'] as $locale) {
                foreach (['label1', 'label2', 'label3', 'label4'] as $label) {
                    $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'LLL:' . self::TL . 'locallang.xlf:' . $label];
                }
                $steps[] = ['op' => 'parsedData', 'file' => self::TL . 'locallang.xlf', 'locale' => $locale];
            }
            yield $name => ['configuration' => ['resourceOverrides' => $overrides], 'steps' => $steps];
        }
        $core = 'EXT:core/Resources/Private/Language/locallang_common.xlf';
        foreach (['locallang_common_override.xlf', 'override-without-targets/locallang_common_override.xlf'] as $override) {
            $steps = [];
            foreach (['default', 'fr', 'de', 'en'] as $locale) {
                foreach (['about', 'help', 'ok', 'cancel'] as $label) {
                    $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'LLL:' . $core . ':' . $label];
                }
            }
            yield 'upstream core overrides ' . $override => [
                'configuration' => ['resourceOverrides' => [$core => [self::TL . $override], 'fr' => [$core => [self::TL . 'fr.locallang_common_override.xlf']]]],
                'steps' => $steps,
            ];
        }
    }

    private function ownScenarios(): \Generator
    {
        $file = self::OWN . 'locallang.xlf';
        $ids = ['plain', 'sprintf', 'sprintf_positional', 'sprintf_three', 'percent', 'invalid_format', 'unicode', 'empty', 'whitespace', 'only_default',
            'english_variant', 'only_en', 'deprecated', 'deprecated.x-unused', 'both', 'both.x-unused', 'files', 'single_form', 'icu_lookalike', 'icu_broken', '42',
            'with.dot', 'colon:id', 'html', 'en', 'de', 'zero', 'empty_target', 'de_only', 'ch_only', 'fr_only', 'missing', ''];
        $locales = ['default', 'en', 'de', 'de-CH', 'de_CH', 'de-DE', 'fr', 'fr-CA', 'fr_CA', 'lb', 'it', 'xx', 'en-US', 'en_GB.UTF-8', ['name' => 'de-AT'], ['name' => 'de-CH', 'dependencies' => []], ['name' => 'it', 'dependencies' => ['fr', 'de']], ['user' => 'de'], ['user' => ''], ['user' => 'fr_CA']];
        $steps = [];
        foreach ($locales as $locale) {
            $steps[] = ['op' => 'createService', 'service' => $locale];
            foreach ($ids as $id) {
                $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'LLL:' . $file . ':' . $id];
                $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'rust_oracle_localization.messages:' . $id];
                $steps[] = ['op' => 'translate', 'service' => $locale, 'id' => $id, 'domain' => 'rust_oracle_localization.messages'];
            }
            $steps[] = ['op' => 'labelsFromResource', 'service' => $locale, 'file' => $file];
            foreach ([$file, self::OWN . 'locallang_db.xlf', self::OWN . 'xliff2.xlf', self::OWN . 'unapproved.xlf', 'rust_oracle_localization.sets.my_set', 'rust_oracle_localization.sets.other_set', 'rust_oracle_localization.form.tabs', 'rust_oracle_localization.sudo_mode.messages'] as $resource) {
                $steps[] = ['op' => 'parsedData', 'file' => $resource, 'locale' => is_array($locale) && isset($locale['user']) ? null : $locale];
            }
        }
        foreach (['default', 'de'] as $locale) {
            foreach ([
                ['sprintf', [3, 'Berlin']], ['sprintf', ['3', 'Berlin', 'extra']], ['sprintf', [3]], ['sprintf', []], ['sprintf_positional', ['a', 'b']],
                ['sprintf_positional', ['a']], ['sprintf_three', ['a', 'b', 'c']], ['percent', ['x']], ['percent', []], ['invalid_format', [1]], ['plain', [1, 2]],
                ['files', [5]], ['sprintf', [3.5, true]], ['sprintf', [null, false]], ['empty', [1]], ['missing', [1]], ['zero', [1]],
            ] as [$id, $arguments]) {
                $steps[] = ['op' => 'translate', 'service' => $locale, 'id' => $id, 'domain' => $file, 'arguments' => $arguments];
                $steps[] = ['op' => 'translate', 'service' => $locale, 'id' => $id, 'domain' => $file, 'arguments' => $arguments, 'default' => 'Default %s'];
                $steps[] = ['op' => 'label', 'service' => $locale, 'reference' => 'LLL:' . $file . ':' . $id, 'arguments' => $arguments];
            }
            foreach (['plain', 'missing', 'empty'] as $id) {
                foreach (['', 'Default', '0'] as $default) {
                    $steps[] = ['op' => 'translate', 'service' => $locale, 'id' => $id, 'domain' => $file, 'default' => $default];
                }
            }
            foreach ([['de' => 'LLL:' . $file . ':plain', 'default' => 'Default text'], ['de' => 'Deutsch'], ['default' => 'Only default'], [], 'LLL:' . $file . ':plain', 'Plain text', ['de' => null], ['de' => 42]] as $input) {
                $steps[] = ['op' => 'translateLabel', 'service' => $locale, 'input' => $input, 'fallback' => 'LLL:' . $file . ':only_default'];
            }
        }
        $steps[] = ['op' => 'overrideLabels', 'use' => 'de', 'service' => 'de', 'file' => $file, 'labels' => ['default' => ['plain' => 'TS default', 'new' => 'TS new'], 'de' => ['sprintf' => 'TS %s', 'empty' => '']]];
        $steps[] = ['op' => 'overrideLabels', 'use' => 'en', 'service' => 'en', 'file' => $file, 'labels' => ['default' => ['plain' => 'TS default'], 'en' => ['only_default' => 'TS en']]];
        $steps[] = ['op' => 'overrideLabels', 'use' => 'de-CH', 'service' => 'de-CH', 'file' => $file, 'labels' => ['de' => ['plain' => 'TS de', 'de_only' => 'TS de only'], 'de-CH' => ['plain' => 'TS de-CH'], 'en' => ['x' => 'TS en x']]];
        $steps[] = ['op' => 'overrideLabels', 'use' => 'en-US', 'service' => 'en-US', 'file' => $file, 'labels' => ['default' => ['plain' => 'TS default for en-US']]];
        foreach (['de', 'en', 'de-CH', 'en-US'] as $service) {
            foreach (['plain', 'new', 'sprintf', 'empty', 'only_default', 'de_only', 'x', 'en', 'de-CH', 'files'] as $id) {
                $steps[] = ['op' => 'translate', 'use' => $service, 'id' => $id, 'domain' => $file];
                $steps[] = ['op' => 'translate', 'service' => $service, 'id' => $id, 'domain' => $file];
                $steps[] = ['op' => 'sL', 'use' => $service, 'input' => 'LLL:' . $file . ':' . $id . ' '];
            }
        }
        yield 'own extension' => ['steps' => $steps];

        $overrides = [
            $file => [self::OWN . 'override.xlf', self::OWN . 'missing-override.xlf', 'typo3conf/l10n/overrides/absolute.xlf'],
            'rust_oracle_localization.messages' => [self::OWN . 'de-specific.xlf'],
            'de' => [$file => [self::OWN . 'de-specific.xlf', 'foo' => 'not a list']],
            'fr' => 'not an array',
            'EXT:core/Resources/Private/Language/locallang_common.xlf' => [self::OWN . 'core_override.xlf'],
            self::OWN . 'locallang_db.xml' => [self::OWN . 'override.xlf'],
            'rust_oracle_localization.sets.my_set' => [self::OWN . 'override.xlf', '/etc/passwd', 'EXT:unknown_ext/x.xlf'],
        ];
        $steps = [];
        foreach (['default', 'en', 'de', 'de-CH', 'fr'] as $locale) {
            foreach (['plain', 'new_key', 'empty', 'absolute_only', 'sprintf', 'only_default'] as $id) {
                $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'LLL:' . $file . ':' . $id];
                $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'rust_oracle_localization.sets.my_set:' . $id];
            }
            foreach (['about', 'ok', 'help'] as $id) {
                $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:' . $id];
                $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'core.common:' . $id];
            }
            foreach ([$file, 'rust_oracle_localization.messages', self::OWN . 'locallang_db.xlf', 'rust_oracle_localization.sets.my_set', 'EXT:core/Resources/Private/Language/locallang_common.xlf'] as $resource) {
                $steps[] = ['op' => 'overrides', 'file' => $resource, 'locale' => $locale];
            }
        }
        $steps[] = ['op' => 'allLabelFiles', 'package' => 'rust_oracle_localization'];
        $steps[] = ['op' => 'findDomains', 'package' => 'rust_oracle_localization'];
        yield 'own overrides' => ['configuration' => ['resourceOverrides' => $overrides], 'steps' => $steps];

        $steps = [];
        foreach (['default', 'de', 'de-CH'] as $locale) {
            foreach (['one', 'two', 'things'] as $id) {
                $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'LLL:' . self::OWN . 'unapproved.xlf:' . $id];
            }
            foreach (['unicode', 'plain'] as $id) {
                $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'LLL:' . $file . ':' . $id];
            }
            foreach (['greeting', 'items', 'old', 'draft'] as $id) {
                $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'LLL:' . self::OWN . 'xliff2.xlf:' . $id];
            }
            $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:cancel'];
        }
        yield 'approval not required' => ['configuration' => ['requireApprovedLocalizations' => false], 'steps' => $steps];

        foreach (['xml,xlf' => 'xml,xlf', 'xlf, xml' => 'xlf, xml', 'empty' => '', 'trailing comma' => 'xlf,'] as $name => $priority) {
            $steps = [];
            foreach (['default', 'de'] as $locale) {
                $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'LLL:' . $file . ':plain'];
                $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'LLL:' . self::OWN . 'locallang.xml:plain'];
                $steps[] = ['op' => 'resolveFile', 'file' => $file, 'locale' => $locale];
                $steps[] = ['op' => 'overrides', 'file' => $file, 'locale' => $locale];
            }
            $steps[] = ['op' => 'findDomains', 'package' => 'rust_oracle_localization'];
            yield 'format priority ' . $name => ['configuration' => ['formatPriority' => $priority, 'resourceOverrides' => [self::OWN . 'locallang.xml' => [self::OWN . 'override.xlf']]], 'steps' => $steps];
        }

        $steps = [];
        foreach (['xx-YY', 'xx_YY', 'xx', 'de-CH', 'lb', 'lb-LU', 'it', 'zz', 'fr-CG', 'de-AT'] as $locale) {
            $steps[] = ['op' => 'createService', 'service' => $locale];
            foreach (['plain', 'files', 'only_default', 'de_only', 'fr_only'] as $id) {
                $steps[] = ['op' => 'sL', 'service' => $locale, 'input' => 'LLL:' . $file . ':' . $id];
            }
        }
        yield 'custom locales' => [
            'configuration' => [
                'userLocales' => ['xx-YY' => 'Custom', 'fr-CG' => 'French (Congo)'],
                'localeDependencies' => ['xx-YY' => ['de'], 'de-CH' => ['fr'], 'lb' => [1 => 'fr'], 'it' => ['de-CH']],
                'availableLocales' => ['de', 'fr'],
            ],
            'steps' => $steps,
        ];

        $steps = [];
        foreach ([self::OWN . 'Collision/locallang.xlf', self::OWN . 'Collision/messages.xlf', 'rust_oracle_localization.collision.messages'] as $resource) {
            foreach (['a', 'b', 'c'] as $id) {
                $steps[] = ['op' => 'translate', 'service' => 'default', 'id' => $id, 'domain' => $resource];
            }
            $steps[] = ['op' => 'parsedData', 'file' => $resource, 'locale' => 'default'];
        }
        $steps[] = ['op' => 'parsedData', 'file' => self::OWN . 'Collision/locallang.xlf', 'locale' => 'de', 'renew' => true];
        foreach ([null, 'de', 'en', 'default', 'de_CH', ['name' => 'de-CH', 'dependencies' => ['default', 'fr', 'default']], ['name' => 'en', 'dependencies' => ['default']], ['name' => 'de', 'dependencies' => ['de', 'en']]] as $locale) {
            $steps[] = ['op' => 'parsedData', 'file' => $file, 'locale' => $locale];
            $steps[] = ['op' => 'parsedData', 'file' => $file, 'locale' => $locale, 'renew' => true];
        }
        foreach (['EXT:seo/Resources/Private/Language/locallang_tca.xlf', 'EXT:core/Resources/Private/Language/locallang_tsfe.xlf', 'EXT:core/Resources/Private/Language/locallang_t3lib_fullsearch.xlf', 'EXT:none/Resources/Private/Language/locallang.xlf', 'typo3conf/l10n/overrides/absolute.xlf', 'core.nonexistent', 'not a domain'] as $resource) {
            $steps[] = ['op' => 'parsedData', 'file' => $resource, 'locale' => 'de'];
        }
        $steps[] = ['op' => 'sL', 'service' => 'default', 'input' => 'LLL:EXT:seo/Resources/Private/Language/locallang_tca.xlf:pages.seo_title'];
        $steps[] = ['op' => 'sL', 'service' => 'de', 'input' => 'LLL:' . self::OWN . 'half-broken.xlf:a'];
        $steps[] = ['op' => 'sL', 'service' => 'default', 'input' => 'LLL:' . self::OWN . 'half-broken.xlf:b'];
        $steps[] = ['op' => 'sL', 'service' => 'de', 'input' => 'LLL:' . $file . ':plain'];
        $steps[] = ['op' => 'sL', 'service' => 'de', 'input' => 'LLL:' . $file . ':files'];
        $steps[] = ['op' => 'sL', 'service' => 'de', 'input' => 'LLL:' . self::OWN . 'locallang_db.xlf:title'];
        $steps[] = ['op' => 'sL', 'service' => 'default', 'input' => 'LLL:' . self::OWN . 'broken.xlf:a'];
        $steps[] = ['op' => 'sL', 'service' => 'default', 'input' => 'LLL:' . $file . ':plain'];
        $steps[] = ['op' => 'sL', 'service' => 'fr', 'input' => 'LLL:' . $file . ':plain'];
        $steps[] = ['op' => 'parsedData', 'file' => self::OWN . 'locallang_db.xlf', 'locale' => 'default'];
        $steps[] = ['op' => 'parsedData', 'file' => $file, 'locale' => 'de bad'];
        yield 'translator state' => ['steps' => $steps];
    }

    private function utilityScenarios(): \Generator
    {
        $steps = [];
        foreach ([
            ['key1', 'label_test', 'da'], ['key2', 'label_test', 'da'], ['key1', 'label_test', 'ru'], ['key2', 'label_test', 'ru'], ['key2', 'label_test', 'xx'],
            ['LLL:EXT:label_test/Resources/Private/Language/locallang.xlf:key1', null, 'da'], ['LLL:label_test.messages:key1', null, 'da'],
            ['LLL:label_test.actions:key1', null, 'da'], ['label_test.messages:key1', null, 'da'], ['label_test.actions:key1', null, 'da'],
            ['key1', 'label_test.messages', 'da'], ['key1', 'label_test.actions', 'da'], ['key1', 'LabelTest', 'de'], ['key1', 'label_test', 'de'], ['key1', 'label_test', 'da_alt'],
            ['key2', 'label_test', 'da_alt'], ['key4', 'label_test', 'da'], ['key4', 'label_test', 'da_alt'], ['key5', 'label_test', 'da'], ['key6', 'label_test', 'ru'],
            ['keyWithPlaceholder', 'label_test', 'default', [100]], ['keyWithPlaceholderAndNoArguments', 'label_test', 'default', []],
            ['keyWithPlaceholderAndNoArguments', 'label_test', 'da', []], ['keyWithPlaceholder', 'label_test', 'default', [4, 8, 15, 16, 23, 42]],
            ['keyWithPlaceholder', 'label_test', 'default'], ['keyWithPlaceholders', 'label_test', 'default', ['abc', 42]], ['keyWithPlaceholders', 'label_test', 'default', [42, 'abc']],
            ['keyWithValueError', 'label_test', 'default'], ['keyWithPlaceholders', 'label_test', 'default', ['abc']], ['keyWithValueError', 'label_test', 'default', [47, 11, 8, 15]],
            ['', 'extbase'], ['', 'extbase', 'default', ['argument']], ['foo/bar', ''], ['core.form.tabs:', ''], ['foo', null], ['nope:key', null], ['LLL:nope.domain:key', null],
            ['label_test.messages:', null], ['LLL:EXT:label_test/Resources/Private/Language/locallang.xlf:', null], ['LLL:EXT:', null],
            ['LLL:EXT:rust_oracle_localization/Resources/Private/Language/locallang.xlf:colon:id', null], ['colon:id', 'rust_oracle_localization'],
            ['rust_oracle_localization.messages:colon:id', null], ['rust_oracle_localization.messages: plain ', null], ['plain', 'rust_oracle_localization.sets.my_set'],
            ['label', 'rust_oracle_localization.sets.my_set', 'de'], ['plain', 'RustOracleLocalization', 'de-CH'], ['plain', 'rust_oracle_localization', ['name' => 'de-CH']],
            ['plain', 'rust_oracle_localization', ['name' => 'de-CH', 'dependencies' => ['fr']]], ['plain', '0'], ['plain', 'rust_oracle_localization', 'lb'],
            ['localized.to.de', 'test_translate', 'de'], ['localized.to.de_at', 'test_translate', 'de-AT'], ['localized.to.de_at', 'test_translate', 'de_AT'],
            ['localized.to.de_ch', 'test_translate', 'de-CH'], ['localized.to.de_ch', 'test_translate', 'de_CH'], ['localized.to.en', 'test_translate', 'en'],
            ['localized.to.en', 'test_translate', 'en-US'], ['localized.to.en', 'test_translate', 'default'], ['form.legend:example', 'test_translate', 'de'],
            ['LLL:EXT:test_translate/Resources/Private/Language/locallang.xlf:form.legend:example', null, 'de'], ['shortcut.title', 'test_translate', 'default', ['a', 'b', 'c', 7]],
            ['shortcut.title', 'test_translate', 'default', ['a', 'b']], ['wizard', 'test_label_alias.wizard', 'default'], ['test_label_alias.wizard:wizard', null, 'default'],
            ['key1', 'label_test', ['name' => 'da-DK']], ['key1', 'label_test', ['name' => 'da-DK', 'dependencies' => ['ru']]],
        ] as $case) {
            $steps[] = ['op' => 'utility', 'key' => $case[0], 'extensionName' => $case[1], 'languageKey' => $case[2] ?? 'default', 'arguments' => $case[3] ?? null];
        }
        $typoScripts = [
            'labels' => ['plugin.' => ['tx_labeltest.' => ['_LOCAL_LANG.' => [
                'default.' => ['key3' => 'English label for key3 from TypoScript', 'key6' => 'key6 TypoScript label overridden only for English'],
                'da.' => ['key1' => 'key1 value from TS core', 'key3' => 'top level', 'key3.' => ['subkey1' => 'key3.subkey1 value from TypoScript', 'subkey2.' => ['subsubkey' => 'key3.subkey2.subsubkey value from TypoScript']]],
            ]]]],
            'clear' => ['plugin.' => ['tx_labeltest.' => ['_LOCAL_LANG.' => ['da.' => ['key1' => '', 'key4' => 'override']]]]],
            'core' => ['plugin.' => ['tx_core.' => ['_LOCAL_LANG.' => ['da.' => ['key1' => 'I am a new key and there is no xlf file'], 'ru.' => ['key1' => 'I am a new key and there is no xlf file']]]]],
            'plugin' => ['plugin.' => [
                'tx_labeltest.' => ['_LOCAL_LANG.' => ['da.' => ['key1' => 'extension wide', 'key2' => 'extension wide 2'], 'en.' => ['key1' => 'en from TS']]],
                'tx_labeltest_pi1.' => ['_LOCAL_LANG.' => ['da.' => ['key1' => 'plugin specific'], 'ru.' => ['key2' => 'plugin ru']]],
            ]],
            'odd' => ['plugin.' => ['tx_labeltest.' => ['_LOCAL_LANG.' => ['da' => 'string language', 'ru.' => 'not an array', 'de.' => ['10' => 'numeric', '0.' => ['a' => 'zero parent'], 'key1.' => ['_typoScriptNodeValue' => 'x']]]]]],
            'own' => ['plugin.' => ['tx_rustoraclelocalization.' => ['_LOCAL_LANG.' => ['default.' => ['plain' => 'TS default plain'], 'de.' => ['plain' => 'TS de plain', 'sprintf' => 'TS %s'], 'de-CH.' => ['ch_only' => 'TS CH']]]]],
            'none' => null,
        ];
        foreach ($typoScripts as $typoScript) {
            foreach ([['key1', 'label_test', 'da'], ['key6', 'label_test', 'default'], ['key6', 'label_test', 'da'], ['key6', 'label_test', 'ru'], ['key2', 'label_test', 'da'], ['key3', 'label_test', 'da'],
                ['key3.subkey1', 'label_test', 'da'], ['key3.subkey2.subsubkey', 'label_test', 'da'], ['LLL:EXT:label_test/Resources/Private/Language/locallang.xlf:key1', null, 'da'],
                ['label_test.messages:key1', null, 'da'], ['label_test.actions:key1', null, 'da'], ['key1', 'label_test.messages', 'da'], ['key1', 'label_test.actions', 'da'],
                ['key4', 'label_test', 'da'], ['missingkey', 'label_test', 'da'], ['key1', 'core', 'da'], ['key1', 'core', 'ru'], ['key1', 'label_test', 'ru'], ['key2', 'label_test', 'ru'],
                ['key1', 'label_test', 'en'], ['10', 'label_test', 'de'], ['zero parent', 'label_test', 'de'], ['a', 'label_test', 'de'], ['key1', 'label_test', 'de'],
                ['plain', 'rust_oracle_localization', 'de'], ['plain', 'rust_oracle_localization', 'de-CH'], ['ch_only', 'rust_oracle_localization', 'de-CH'], ['sprintf', 'rust_oracle_localization', 'de', ['x']],
                ['plain', 'rust_oracle_localization', 'default'], ['plain', 'rust_oracle_localization', 'fr']] as $case) {
                foreach ([null, 'pi1', 'Pi1'] as $pluginName) {
                    $step = ['op' => 'utility', 'key' => $case[0], 'extensionName' => $case[1], 'languageKey' => $case[2], 'arguments' => $case[3] ?? null, 'typoscript' => $typoScript];
                    if ($pluginName !== null) {
                        $step['pluginName'] = $pluginName;
                    }
                    $steps[] = $step;
                }
            }
        }
        yield 'extbase localization utility' => ['steps' => $steps];
    }

    private function domainScenarios(): \Generator
    {
        $steps = [];
        $domains = ['core.messages', 'core.common', 'core.core', 'core.form.tabs', 'core.iso.countries', 'core.nonexistent', 'backend.layout', 'backend.toolbar', 'backend.modules.list',
            'test_translation_domain.messages', 'test_translation_domain.toolbar', 'test_translation_domain.sudo_mode', 'test_translation_domain.form.tabs',
            'test_translation_domain.sudo_mode.messages', 'test_translation_domain.sets.test_set', 'test_translation_domain.tabs', 'test_translation_domain.non-existent-resource',
            'test_translation_domain.content_blocks.content_elements.foo.language.labels', 'test_label_alias.wizards', 'test_label_alias.wizard', 'label_test.messages', 'label_test.actions',
            'label_test.da_alt', 'rust_oracle_localization.messages', 'rust_oracle_localization.db', 'rust_oracle_localization.override', 'rust_oracle_localization.de-specific',
            'rust_oracle_localization.form.tabs', 'rust_oracle_localization.collision.messages', 'rust_oracle_localization.sets.my_set', 'rust_oracle_localization.sets.other_set',
            'rust_oracle_localization.xliff2', 'rust_oracle_localization.broken', 'rust_oracle_localization.half_broken', 'unknown_ext.messages', 'Core.messages', 'core', '',
            'EXT:core/Resources/Private/Language/locallang.xlf', '/instance/typo3conf/l10n/overrides/absolute.xlf', 'typo3conf/l10n/overrides/absolute.xlf', 'fluid_styled_content.messages',
            'typo3tests/test-translation-domain.messages', 'core.messages:key', "core.messages\n"];
        foreach ($domains as $domain) {
            $steps[] = ['op' => 'mapDomain', 'domain' => str_replace('/instance', Environment::getProjectPath(), $domain)];
        }
        foreach (['LLL:anything', 'core.messages:key', 'core.nonexistent:key', 'no colon', 'Hello: world', 'a.b:c', 'rust_oracle_localization.sets.my_set:label', 'EXT:core/x.xlf:y', ':', 'core.common:'] as $value) {
            $steps[] = ['op' => 'isLabelReference', 'value' => $value];
        }
        foreach (['rust_oracle_localization', 'test_translation_domain', 'typo3tests/test-translation-domain', 'test_label_alias', 'label_test', 'test_translate', 'test_localization', 'core', 'backend', 'form', 'unknown_ext', 'typo3/cms-core'] as $package) {
            $steps[] = ['op' => 'findDomains', 'package' => $package];
            $steps[] = ['op' => 'findDomainsByLocale', 'package' => $package];
            $steps[] = ['op' => 'allLabelFiles', 'package' => $package];
        }
        $files = [self::OWN . 'locallang.xlf', self::OWN . 'locallang_db.xlf', self::OWN . 'de.locallang.xlf', self::OWN . 'locallang', self::OWN . 'locallang.XLF', self::OWN . 'missing.xlf',
            'EXT:test_translate/Resources/Private/Language/locallang.xlf', 'EXT:label_test/Resources/Private/Language/locallang.xlf', 'EXT:core/Resources/Private/Language/locallang_common.xlf',
            'EXT:core/Resources/Private/Language/Iso/countries.xlf', 'EXT:rust_oracle_localization/Configuration/Sets/OtherSet/labels.xlf', 'typo3conf/l10n/overrides/absolute.xlf',
            'EXT:unknown_ext/Resources/Private/Language/locallang.xlf', 'EXT:core/../core/Resources/Private/Language/locallang_common.xlf', 'rust_oracle_localization.messages'];
        foreach ($files as $file) {
            foreach (['default', 'en', 'de', 'de-CH', 'de_CH', 'de-AT', 'fr', 'fr-CA', 'fr_CA', 'da', 'da_alt', 'lb', 'es'] as $locale) {
                $steps[] = ['op' => 'resolveFile', 'file' => $file, 'locale' => $locale];
            }
        }
        yield 'domains and files' => ['steps' => $steps];
    }

    private function corpusScenarios(): \Generator
    {
        $extensions = array_merge(['core', 'backend', 'frontend', 'extbase', 'fluid'], $this->coreExtensionsToLoad);
        foreach ($extensions as $extension) {
            $steps = [];
            foreach ($this->labelFiles($extension) as $file) {
                foreach ($this->ids($file) as $id) {
                    $steps[] = ['op' => 'sL', 'service' => 'default', 'input' => 'LLL:' . $file . ':' . $id];
                }
                foreach (['de', 'fr'] as $locale) {
                    $steps[] = ['op' => 'parsedData', 'file' => $file, 'locale' => $locale];
                }
            }
            if (in_array($extension, ['core', 'backend'], true)) {
                foreach (['EXT:' . $extension . '/Resources/Private/Language/locallang_core.xlf', 'EXT:' . $extension . '/Resources/Private/Language/locallang_common.xlf', 'EXT:' . $extension . '/Resources/Private/Language/locallang_layout.xlf', 'EXT:core/Resources/Private/Language/Iso/countries.xlf'] as $file) {
                    foreach ($this->ids($file) as $id) {
                        $steps[] = ['op' => 'sL', 'service' => 'de', 'input' => 'LLL:' . $file . ':' . $id];
                    }
                }
            }
            yield 'corpus ' . $extension => ['steps' => $steps];
        }
    }
}
