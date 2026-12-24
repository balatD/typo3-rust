<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Configuration;

use PHPUnit\Framework\Attributes\Test;
use Psr\Log\NullLogger;
use TYPO3\CMS\Core\Cache\Backend\NullBackend;
use TYPO3\CMS\Core\Cache\Frontend\PhpFrontend;
use TYPO3\CMS\Core\Package\Cache\PackageStatesPackageCache;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Service\DependencyOrderingService;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records the packages, versions and the loading order of the PackageManager for directories of
 * extensions with a composer.json.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/configuration/oracle/PackageOrderOracleTest.php
 */
final class PackageOrderOracleTest extends FunctionalTestCase
{
    protected bool $initializeDatabase = false;

    private static function manifest(string $key, array $require = [], array $more = []): array
    {
        return array_replace_recursive([
            'name' => 'vendor/' . str_replace('_', '-', $key),
            'type' => 'typo3-cms-extension',
            'version' => '1.0.0',
            'require' => array_fill_keys($require, '*'),
            'extra' => ['typo3/cms' => ['extension-key' => $key, 'Package' => ['providesPackages' => new \stdClass()]]],
        ], $more);
    }

    private static function suggest(string ...$names): array
    {
        return ['suggest' => array_fill_keys($names, '*')];
    }

    /** Directory name => composer.json, the system extensions "core", "backend" and "frontend" are added. */
    private static function cases(): iterable
    {
        yield 'no requirements' => ['b' => self::manifest('b'), 'a' => self::manifest('a')];
        yield 'requirement by composer name' => ['a' => self::manifest('a', ['vendor/b']), 'b' => self::manifest('b')];
        yield 'requirement by extension key' => ['a' => self::manifest('a', ['b']), 'b' => self::manifest('b')];
        yield 'requirements of requirements' => ['a' => self::manifest('a', ['vendor/c', 'vendor/b']), 'b' => self::manifest('b', ['vendor/d']), 'c' => self::manifest('c'), 'd' => self::manifest('d')];
        yield 'requires system extensions' => ['a' => self::manifest('a', ['typo3/cms-core', 'typo3/cms-backend', 'vendor/z', 'typo3/cms-frontend']), 'z' => self::manifest('z')];
        yield 'requires PHP and libraries' => ['a' => self::manifest('a', ['php', 'ext-intl', 'composer-runtime-api', 'psr/log', 'symfony/yaml'])];
        yield 'requires an unknown package' => ['a' => self::manifest('a', ['vendor/missing'])];
        yield 'requires an inactive system extension' => ['a' => self::manifest('a', ['typo3/cms-seo'])];
        yield 'provides a required package' => ['a' => self::manifest('a', ['vendor/library'], ['extra' => ['typo3/cms' => ['Package' => ['providesPackages' => ['vendor/library' => '']]]]])];
        yield 'provides a package with a value' => ['a' => self::manifest('a', ['vendor/library'], ['extra' => ['typo3/cms' => ['Package' => ['providesPackages' => ['vendor/library' => null]]]]])];
        yield 'circular requirements' => ['a' => self::manifest('a', ['vendor/b']), 'b' => self::manifest('b', ['vendor/a'])];
        yield 'suggestion' => ['a' => self::manifest('a', [], self::suggest('vendor/b', 'vendor/missing')), 'b' => self::manifest('b')];
        yield 'suggestion against a requirement' => ['a' => self::manifest('a', [], self::suggest('vendor/b')), 'b' => self::manifest('b', ['vendor/a'])];
        yield 'circular suggestions' => ['a' => self::manifest('a', [], self::suggest('vendor/b')), 'b' => self::manifest('b', [], self::suggest('vendor/a'))];
        yield 'suggestion against indirect requirements' => ['a' => self::manifest('a', [], self::suggest('vendor/c')), 'b' => self::manifest('b', ['vendor/a']), 'c' => self::manifest('c', ['vendor/b'])];
        yield 'replaced package' => ['a' => self::manifest('a', ['vendor/old']), 'b' => self::manifest('b', [], ['replace' => ['vendor/old' => '*']])];
        yield 'replaces a composer name' => ['a' => self::manifest('a', ['vendor/c']), 'b' => self::manifest('b', [], ['replace' => ['vendor/c' => '*']]), 'c' => self::manifest('c')];
        yield 'numeric extension keys' => ['10' => self::manifest('10'), '9' => self::manifest('9', ['vendor/a']), 'a' => self::manifest('a')];
        yield 'version in extra' => ['a' => self::manifest('a', [], ['extra' => ['typo3/cms' => ['version' => '2.3.4']]])];
        yield 'no version' => ['a' => self::manifest('a', [], ['version' => null])];
        foreach (['dev', 'stable', 'alpha', 'beta', 'RC', 'rc', 'unknown', 'test', 'excludeFromUpdates', '', 5] as $state) {
            yield 'state ' . $state => ['a' => self::manifest('a', [], ['state' => $state])];
        }
        yield 'state and no version' => ['a' => self::manifest('a', [], ['state' => 'alpha', 'version' => null])];
        foreach (['1', '1.2', 'v1.2.3', '1.2.3.4', '1.2.3.4.5', '1.0.0-dev', '1.0.0-RC2', '1.0.0+build', 'dev-main', '1.x-dev', '01.2.3', 'x', '', ' 1.0.0 ', '1.2.3-foo', '2024.1.2', '1.2.3-beta.1'] as $version) {
            yield 'version "' . $version . '"' => ['a' => self::manifest('a', [], ['version' => $version])];
            yield 'version "' . $version . '" with state' => ['a' => self::manifest('a', [], ['version' => $version, 'state' => 'beta'])];
        }
        yield 'other type' => ['a' => self::manifest('a', [], ['type' => 'library']), 'b' => self::manifest('b')];
        yield 'no type' => ['a' => self::manifest('a', [], ['type' => null]), 'b' => self::manifest('b')];
        yield 'no extension key' => ['a' => self::manifest('a', [], ['extra' => ['typo3/cms' => ['extension-key' => '']]]), 'b' => self::manifest('b')];
        yield 'directory with another name' => ['my-directory' => self::manifest('a'), 'b' => self::manifest('b', ['vendor/a'])];
        yield 'invalid composer.json' => ['a' => '{', 'b' => self::manifest('b')];
        yield 'invalid extension key' => ['a' => self::manifest('Not Valid'), 'b' => self::manifest('b')];
        yield 'framework type outside of the framework' => ['a' => self::manifest('a', ['vendor/b'], ['type' => 'typo3-cms-framework']), 'b' => self::manifest('b')];
        yield 'fewer dependencies come last' => ['a' => self::manifest('a'), 'b' => self::manifest('b', ['typo3/cms-core'])];
        yield 'the first unknown package' => ['1' => self::manifest('z', ['vendor/y']), '2' => self::manifest('a', ['vendor/x'])];
        yield 'overrides a system extension in another directory' => ['my-frontend' => self::manifest('frontend', [], ['name' => 'typo3/cms-frontend', 'type' => 'typo3-cms-framework'])];
        yield 'overrides a system extension' => ['frontend' => self::manifest('frontend', [], ['name' => 'typo3/cms-frontend', 'type' => 'typo3-cms-framework'])];
        mt_srand(1733400000);
        for ($i = 0; $i < 40; $i++) {
            $keys = range('a', 'h');
            $packages = [];
            foreach ($keys as $position => $key) {
                $names = static fn(int $chance, array $of): array => array_map(
                    static fn(string $name): string => 'vendor/' . $name,
                    array_values(array_filter($of, static fn(string $other): bool => $other !== $key && mt_rand(0, 99) < $chance))
                );
                // The original does not terminate for suggestions with circular requirements
                $circles = $i % 5 === 0;
                $require = $names(30, $circles ? $keys : array_slice($keys, $i % 2 ? 0 : $position, $i % 2 ? $position : null));
                $packages[$key] = self::manifest($key, $require, $circles ? [] : self::suggest(...$names(20, $keys)));
            }
            yield 'random ' . $i => $packages;
        }
    }

    #[Test]
    public function write(): void
    {
        $result = [];
        foreach (self::cases() as $name => $extensions) {
            $result[$name] = ['extensions' => $extensions] + $this->load($extensions);
        }
        file_put_contents(
            rtrim(ORIGINAL_ROOT, '/') . '/crates/configuration/tests/fixtures/package_order.json',
            json_encode($result, JSON_UNESCAPED_SLASHES | JSON_PRETTY_PRINT | JSON_THROW_ON_ERROR) . "\n"
        );
        self::assertCount(count(iterator_to_array(self::cases())), $result);
    }

    private function load(array $extensions): array
    {
        $directory = $this->instancePath . '/typo3temp/packages/';
        GeneralUtility::rmdir($directory, true);
        mkdir($directory);
        foreach ($extensions as $name => $manifest) {
            mkdir($directory . $name);
            file_put_contents($directory . $name . '/composer.json', is_string($manifest) ? $manifest : json_encode($manifest));
        }
        $states = $directory . 'PackageStates.php';
        $packageManager = new class (new DependencyOrderingService(), $states, '') extends PackageManager {
            public array $basePaths;

            protected function getPackageBasePaths()
            {
                return $this->basePaths;
            }

            /** Activates everything found besides the inactive system extensions. */
            public function order(): array
            {
                $paths = $this->scanPackagePathsForExtensions();
                ksort($paths);
                foreach ($paths as $key => $path) {
                    if (str_contains($path, '/typo3/sysext/') && !in_array($key, ['core', 'backend', 'frontend'], true)) {
                        unset($paths[$key]);
                    }
                }
                $this->packageStatesConfiguration['packages'] = [];
                $this->registerPackagesFromConfiguration(array_map(static fn(string $path): array => ['packagePath' => $path], $paths));
                $this->packageStatesConfiguration['packages'] = array_map(static fn(): array => [], $this->packages);
                $this->sortActivePackagesByDependencies();
                return $this->getActivePackages();
            }

            protected function savePackageStates() {}
        };
        $packageManager->basePaths = ['local' => $directory . '*/', 'system' => rtrim(ORIGINAL_ROOT, '/') . '/typo3/sysext/*/'];
        $packageManager->setLogger(new NullLogger());
        $packageManager->setPackageCache(new PackageStatesPackageCache($states, new PhpFrontend('core', new NullBackend())));
        try {
            $packages = [];
            foreach ($packageManager->order() as $key => $package) {
                $packages[] = [(string)$key, $package->getPackageMetaData()->getVersion(), basename($package->getPackagePath())];
            }
            return ['packages' => $packages];
        } catch (\Throwable $exception) {
            return ['exception' => [get_class($exception), $exception->getCode(), $exception->getMessage()]];
        }
    }
}
