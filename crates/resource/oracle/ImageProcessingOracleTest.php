<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Resource;

use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Core\SystemEnvironmentBuilder;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Http\NormalizedParams;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Imaging\GraphicalFunctions;
use TYPO3\CMS\Core\Imaging\ImageManipulation\Area;
use TYPO3\CMS\Core\Imaging\ImageManipulation\CropVariantCollection;
use TYPO3\CMS\Core\Resource\File;
use TYPO3\CMS\Core\Resource\FileInterface;
use TYPO3\CMS\Core\Resource\ProcessedFile;
use TYPO3\CMS\Core\Context\Context;
use TYPO3\CMS\Core\Resource\ResourceFactory;
use TYPO3\CMS\Core\Resource\Service\ImageProcessingService;
use TYPO3\CMS\Core\Schema\TcaSchemaFactory;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records the image processing of FAL with GraphicsMagick and ImageMagick: the command lines
 * `GraphicalFunctions` builds and executes, their results, and the processed files of
 * `File::process()` (previews, crop/scale/mask, SVGs, deferred backend processing) with the rows
 * of `sys_file_processedfile`.
 *
 * `processor_path` points at wrapper scripts that log their arguments, run the real binary and
 * keep its output file, so that the Rust replay can stand in for the binary. Direct calls of
 * `GraphicalFunctions` work on copies of the fixtures in /tmp/typo3-image-oracle/ (with a fixed
 * modification time), which keeps the hashed names of their output deterministic; elsewhere the
 * instance path becomes /instance and these names "@hash".
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/resource/oracle/ImageProcessingOracleTest.php
 */
final class ImageProcessingOracleTest extends FunctionalTestCase
{
    private const MTIME = 1767225600;
    private const DIRECT_PATH = '/tmp/typo3-image-oracle/';
    private const IMAGES = 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/';
    private const FRONTEND_IMAGES = 'typo3/sysext/frontend/Tests/Functional/Fixtures/Images/';

    /** The fixtures by name: path below the repository. */
    private const FIXTURES = [
        'file.jpg' => self::IMAGES . 'file.jpg',
        'file.png' => self::IMAGES . 'file.png',
        'file.gif' => self::IMAGES . 'file.gif',
        'file.svg' => self::IMAGES . 'file.svg',
        'logo.png' => self::FRONTEND_IMAGES . 'typo3-logo.png',
        'portrait.jpg' => self::FRONTEND_IMAGES . 'kasper-skarhoj1.jpg',
        'large.jpg' => self::FRONTEND_IMAGES . 'team-t3board10.jpg',
        'small.jpg' => 'typo3/sysext/core/Tests/Functional/Utility/File/Fixtures/temp.jpg',
        'clear.gif' => 'typo3/sysext/core/Tests/Unit/Utility/Fixtures/clear.gif',
        'viewbox.svg' => 'typo3/sysext/frontend/Tests/Functional/Fixtures/ViewHelperImages/ImageViewHelperTest1.svg',
    ];

    /**
     * Direct calls of `GraphicalFunctions`: method and arguments. Options may hold an area as
     * `['@area' => [x, y, width, height]]`.
     */
    private const DIRECT_CALLS = [
        ['resize', 'file.jpg', 'jpg', '100', '', '', [], false],
        ['resize', 'file.jpg', 'web', '100m', '100m', '', ['sample' => true], false],
        ['resize', 'file.png', 'png', '50c', '50c', '', [], false],
        ['resize', 'file.png', 'jpg', '120', '60', '-quality 50', [], false],
        ['resize', 'file.gif', 'gif', '300', '', '', [], false],
        ['resize', 'portrait.jpg', '', '150c-50', '150c+30', '', [], false],
        ['resize', 'large.jpg', 'png', '', '', '', ['crop' => ['@area' => [10, 20, 300, 200]]], false],
        ['resize', 'large.jpg', 'jpg', '200', '', '', ['crop' => '{"x":100,"y":50,"width":400,"height":300}'], false],
        ['resize', 'large.jpg', 'jpg', '', '', '', ['crop' => '20,30,500,250', 'maxW' => 120], false],
        ['resize', 'file.jpg', 'jpg', '200', '85', '', ['noScale' => 1], false],
        ['resize', 'file.jpg', 'jpg', '', '', '', [], true],
        ['resize', 'file.jpg', 'webp', '100', '', '', [], false],
        ['resize', 'file.jpg', 'avif', '100', '', '', [], false],
        ['resize', 'file.jpg', 'jpg', '80', '', '', ['stripProfile' => true], false],
        ['resize', 'file.jpg', 'jpg', '80', '', '', ['stripProfile' => false], false],
        ['resize', 'logo.png', 'png', '', '', '', ['minW' => 300, 'maxH' => 200], false],
        ['resize', 'clear.gif', 'png', '10', '10', '', [], false],
        ['resize', 'file.svg', 'png', '100', '', '', [], false],
        ['resize', 'missing.jpg', 'jpg', '100', '', '', [], false],
        ['resize', 'file.jpg', 'jpg', '100', '', '', ['frame' => 0], false],
        ['convert', 'file.gif', 'png'],
        ['identify', 'file.png'],
        ['identify', 'file.svg'],
        ['dimensions', 'file.svg'],
        ['dimensions', 'viewbox.svg'],
        ['dimensions', 'portrait.jpg'],
        ['mask', 'file.png', 'mask.png', 'logo.png', 'file.gif', '-geometry 200x85!', []],
    ];

    /**
     * Processing scenarios: file, task type, configuration (areas as `['@area' => …]`, files as
     * `['@file' => name]`, crop variants as `['@cropVariant' => [json, id]]`), backend request.
     * "volatile" scenarios carry files in their configuration, whose times make the checksum differ
     * between runs; "process" scenarios process the deferred file like `/typo3/image/process`.
     */
    private const SCENARIOS = [
        ['file.jpg', 'Image.Preview', [], false],
        ['large.jpg', 'Image.Preview', ['width' => 100, 'height' => 100], false],
        ['small.jpg', 'Image.Preview', ['width' => 100, 'height' => 100], false],
        ['file.png', 'Image.Preview', ['width' => '30', 'height' => '20', 'foo' => 'bar'], false],
        ['large.jpg', 'Image.CropScaleMask', ['width' => '300c', 'height' => '200'], false],
        ['portrait.jpg', 'Image.CropScaleMask', ['maxWidth' => 150], false],
        ['file.png', 'Image.CropScaleMask', ['width' => 400], false],
        ['file.jpg', 'Image.CropScaleMask', ['width' => 100, 'fileExtension' => 'png'], false],
        ['file.gif', 'Image.CropScaleMask', ['width' => '100'], false],
        ['logo.png', 'Image.CropScaleMask', ['width' => 100, 'height' => 100, 'additionalParameters' => '-rotate 90'], false],
        ['large.jpg', 'Image.CropScaleMask', ['width' => '200', 'crop' => ['@cropVariant' => ['{"default":{"cropArea":{"x":0.1,"y":0.2,"width":0.5,"height":0.4},"selectedRatio":"NaN","focusArea":null}}', 'default']]], false],
        ['large.jpg', 'Image.CropScaleMask', ['maxWidth' => '120', 'crop' => '{"x":10,"y":10,"width":200,"height":100}'], false],
        ['file.jpg', 'Image.CropScaleMask', ['width' => 300, 'noScale' => 1], false],
        ['file.jpg', 'Image.CropScaleMask', ['width' => 200, 'height' => 85], false],
        ['large.jpg', 'Image.CropScaleMask', ['width' => '300c', 'height' => '200'], false],
        ['file.svg', 'Image.CropScaleMask', ['width' => 50], false],
        ['viewbox.svg', 'Image.Preview', [], false],
        ['portrait.jpg', 'Image.Preview', ['width' => 40, 'height' => 40], true],
        ['large.jpg', 'Image.CropScaleMask', ['width' => '500c', 'height' => '100c'], true],
        ['portrait.jpg', 'Image.Preview', ['width' => 60, 'height' => 60], true, 'process'],
        ['file.png', 'Image.CropScaleMask', ['width' => '50c', 'height' => '50c', 'maskImages' => ['maskImage' => ['@file' => 'logo.png'], 'backgroundImage' => ['@file' => 'file.gif']]], false, 'volatile'],
        ['clear.gif', 'Image.Unknown', [], false],
    ];

    /** Binaries the wrapper scripts stand in for. */
    private const BINARIES = ['gm', 'convert', 'identify', 'composite'];

    private const PROCESSORS = ['GraphicsMagick' => 'gm', 'ImageMagick' => 'im'];

    protected array $coreExtensionsToLoad = [];

    private string $root;
    private bool $normalizeHashes = false;
    /** The rows of `sys_file_processedfile` and the files after the previous scenario. */
    private array $previousRows = [];
    private array $previousFiles = [];

    #[Test]
    public function record(): void
    {
        $this->root = rtrim(ORIGINAL_ROOT, '/');
        $this->importCSVDataSet($this->root . '/typo3/sysext/core/Tests/Functional/Fixtures/be_users.csv');
        $this->setUpBackendUser(1);
        $processorPath = $this->instancePath . '/oracle-processor/';
        $this->createWrappers($processorPath);
        $this->provideDirectFixtures();
        $baseGfx = $GLOBALS['TYPO3_CONF_VARS']['GFX'];
        $recording = [
            'mtime' => self::MTIME,
            'fixtures' => self::FIXTURES,
            'direct' => [],
            'scenarios' => [],
        ];
        foreach (self::PROCESSORS as $processor => $folder) {
            $GLOBALS['TYPO3_CONF_VARS']['GFX'] = array_replace($baseGfx, [
                'processor' => $processor,
                'processor_path' => $processorPath,
            ]);
            foreach (self::DIRECT_CALLS as $call) {
                $recording['direct'][] = $this->recordDirectCall($processor, $call, $processorPath);
            }
        }
        $recording['configuration'] = $this->normalize($this->configuration());
        $recording['environment'] = $this->normalize(['tca' => $this->effectiveTca(), 'schema' => $this->schema()]);
        $recording['before'] = $this->normalize(['database' => $this->database()]);
        $this->normalizeHashes = true;
        foreach (self::PROCESSORS as $processor => $folder) {
            $GLOBALS['TYPO3_CONF_VARS']['GFX'] = array_replace($baseGfx, [
                'processor' => $processor,
                'processor_path' => $processorPath,
            ]);
            $this->provideFalFixtures($folder);
            foreach (self::SCENARIOS as $scenario) {
                $recording['scenarios'][] = $this->recordScenario($processor, $folder, $scenario, $processorPath);
            }
        }
        $recording['configuration']['GFX'] = $this->normalize(array_replace($baseGfx, ['processor_path' => $processorPath]));
        $directory = dirname(__DIR__) . '/tests/fixtures/imaging';
        @mkdir($directory, 0777, true);
        file_put_contents(
            $directory . '/image-processing.json',
            json_encode($recording, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR | JSON_INVALID_UTF8_SUBSTITUTE) . "\n"
        );
        self::assertNotEmpty($recording['scenarios']);
    }

    private function createWrappers(string $path): void
    {
        GeneralUtility::mkdir_deep($path . 'calls/');
        file_put_contents($path . 'counter', '0');
        $script = <<<'SH'
            #!/bin/sh
            dir=$(dirname "$0")
            name=$(basename "$0")
            n=$(cat "$dir/counter")
            echo $((n + 1)) > "$dir/counter"
            for argument in "$name" "$@"; do printf '%s\0' "$argument"; done > "$dir/calls/$n.argv"
            "/usr/bin/$name" "$@" > "$dir/calls/$n.stdout" 2> "$dir/calls/$n.stderr"
            status=$?
            echo "$status" > "$dir/calls/$n.status"
            cat "$dir/calls/$n.stdout"
            eval "last=\${$#}"
            if [ -f "$last" ]; then cp "$last" "$dir/calls/$n.out"; fi
            exit $status
            SH;
        foreach (self::BINARIES as $binary) {
            file_put_contents($path . $binary, $script . "\n");
            chmod($path . $binary, 0755);
        }
    }

    /**
     * The executions of the wrappers since the last call, with the output files they wrote.
     */
    private function executions(string $path): array
    {
        $executions = [];
        $count = (int)file_get_contents($path . 'counter');
        for ($n = 0; $n < $count; $n++) {
            $argv = explode("\0", rtrim((string)file_get_contents($path . 'calls/' . $n . '.argv'), "\0"));
            $output = is_file($path . 'calls/' . $n . '.out') ? (string)file_get_contents($path . 'calls/' . $n . '.out') : null;
            $executions[] = [
                'argv' => $argv,
                'status' => (int)trim((string)file_get_contents($path . 'calls/' . $n . '.status')),
                'stdout' => (string)file_get_contents($path . 'calls/' . $n . '.stdout'),
                'output' => $output === null ? null : base64_encode($output),
            ];
        }
        GeneralUtility::rmdir($path . 'calls', true);
        GeneralUtility::mkdir_deep($path . 'calls/');
        file_put_contents($path . 'counter', '0');
        return $executions;
    }

    private function provideDirectFixtures(): void
    {
        GeneralUtility::rmdir(self::DIRECT_PATH, true);
        @mkdir(self::DIRECT_PATH, 0777, true);
        foreach (self::FIXTURES as $name => $source) {
            copy($this->root . '/' . $source, self::DIRECT_PATH . $name);
            touch(self::DIRECT_PATH . $name, self::MTIME);
        }
    }

    private function provideFalFixtures(string $folder): void
    {
        $directory = $this->instancePath . '/fileadmin/' . $folder . '/';
        GeneralUtility::mkdir_deep($directory);
        foreach (self::FIXTURES as $name => $source) {
            copy($this->root . '/' . $source, $directory . $name);
            touch($directory . $name, self::MTIME);
        }
        foreach (array_keys(self::FIXTURES) as $name) {
            $this->get(ResourceFactory::class)->retrieveFileOrFolderObject('fileadmin/' . $folder . '/' . $name);
        }
    }

    private function options(array $options, string $folder = ''): array
    {
        foreach ($options as $key => $value) {
            if (is_array($value) && isset($value['@area'])) {
                $options[$key] = new Area(...array_map('floatval', $value['@area']));
            } elseif (is_array($value) && isset($value['@file'])) {
                $options[$key] = $this->get(ResourceFactory::class)->retrieveFileOrFolderObject('fileadmin/' . $folder . '/' . $value['@file']);
            } elseif (is_array($value) && isset($value['@cropVariant'])) {
                $options[$key] = $value;
            } elseif (is_array($value)) {
                $options[$key] = $this->options($value, $folder);
            }
        }
        return $options;
    }

    private function recordDirectCall(string $processor, array $call, string $processorPath): array
    {
        $graphicalFunctions = GeneralUtility::makeInstance(GraphicalFunctions::class);
        $method = $call[0];
        $entry = ['processor' => $processor, 'call' => $call];
        try {
            $result = match ($method) {
                'resize' => $graphicalFunctions->resize(self::DIRECT_PATH . $call[1], $call[2], $call[3], $call[4], $call[5], $this->options($call[6]), $call[7])?->toLegacyArray(),
                'convert' => $graphicalFunctions->convert(self::DIRECT_PATH . $call[1], $call[2])?->toLegacyArray(),
                'identify' => $graphicalFunctions->imageMagickIdentify(self::DIRECT_PATH . $call[1]),
                'dimensions' => $graphicalFunctions->getImageDimensions(self::DIRECT_PATH . $call[1]),
                'mask' => $graphicalFunctions->mask(
                    self::DIRECT_PATH . $call[1],
                    Environment::getPublicPath() . '/typo3temp/' . $call[2],
                    self::DIRECT_PATH . $call[3],
                    self::DIRECT_PATH . $call[4],
                    $call[5],
                    $call[6]
                ),
            };
            $entry['result'] = $result;
        } catch (\Throwable $e) {
            $entry['exception'] = ['class' => get_class($e), 'code' => $e->getCode(), 'message' => $e->getMessage()];
        }
        $entry['commands'] = $graphicalFunctions->IM_commands;
        $entry['executions'] = $this->executions($processorPath);
        if ($method === 'mask') {
            $output = Environment::getPublicPath() . '/typo3temp/' . $call[2];
            $entry['output'] = is_file($output) ? ['size' => filesize($output), 'sha1' => sha1_file($output)] : null;
            @unlink($output);
        }
        return $this->normalize($entry);
    }

    private function recordScenario(string $processor, string $folder, array $scenario, string $processorPath): array
    {
        [$name, $taskType, $configuration, $backend] = $scenario;
        $volatile = ($scenario[4] ?? '') === 'volatile';
        $entry = ['processor' => $processor, 'folder' => $folder, 'scenario' => $scenario];
        unset($GLOBALS['TYPO3_REQUEST']);
        if ($backend) {
            $request = (new ServerRequest('https://example.com/typo3/index.php'))
                ->withAttribute('applicationType', SystemEnvironmentBuilder::REQUESTTYPE_BE);
            $GLOBALS['TYPO3_REQUEST'] = $request->withAttribute('normalizedParams', NormalizedParams::createFromRequest($request));
        }
        $file = $this->get(ResourceFactory::class)->retrieveFileOrFolderObject('fileadmin/' . $folder . '/' . $name);
        self::assertInstanceOf(File::class, $file);
        $options = $this->options($configuration, $folder);
        if (isset($options['crop']['@cropVariant'])) {
            [$json, $id] = $options['crop']['@cropVariant'];
            $options['crop'] = CropVariantCollection::create($json)->getCropArea($id)->makeAbsoluteBasedOnFile($file);
        }
        try {
            $processed = $file->process($taskType, $options);
            if (($scenario[4] ?? '') === 'process') {
                $processed = $this->get(ImageProcessingService::class)->process($processed->getUid());
            }
            $entry['result'] = [
                'uid' => $processed->getUid(),
                'identifier' => $processed->getIdentifier(),
                'name' => $processed->getName(),
                'usesOriginalFile' => $processed->usesOriginalFile(),
                'publicUrl' => $processed->getPublicUrl(),
                'width' => $processed->getProperty('width'),
                'height' => $processed->getProperty('height'),
                'checksum' => $processed->getProperty('checksum'),
                'exists' => $processed->exists(),
                'isProcessed' => $processed->isProcessed(),
            ];
        } catch (\Throwable $e) {
            $entry['exception'] = ['class' => get_class($e), 'code' => $e->getCode(), 'message' => $e->getMessage()];
        }
        unset($GLOBALS['TYPO3_REQUEST']);
        // Every scenario is a request of its own.
        $this->get(Context::class)->unsetAspect('fileProcessing');
        $entry['executions'] = $this->executions($processorPath);
        $entry['rows'] = $this->processedFileRows();
        $entry['files'] = $this->files();
        $entry = $this->normalizeChecksums($this->normalize($entry));
        $entry['volatile'] = $volatile;
        $rows = array_column($entry['rows'], null, 'uid');
        $files = $entry['files'];
        $entry['rows'] = self::changes($this->previousRows, $rows);
        $entry['files'] = self::changes($this->previousFiles, $files);
        $this->previousRows = $rows;
        $this->previousFiles = $files;
        return $entry;
    }

    /**
     * The checksums of processed files with file objects (masks) in their configuration hash file
     * times; they and the serialized configuration become placeholders in every entry.
     */
    private function normalizeChecksums(array $entry): array
    {
        $checksums = [];
        foreach ($entry['rows'] as $index => $row) {
            if (str_contains((string)$row['configuration'], '"maskImage"')) {
                $checksums[] = $row['checksum'];
                $entry['rows'][$index]['configuration'] = '@configuration';
                $entry['rows'][$index]['configurationsha1'] = '@configuration';
            }
        }
        $replace = static function (mixed $value) use (&$replace, $checksums): mixed {
            if (is_array($value)) {
                $result = [];
                foreach ($value as $key => $item) {
                    $result[is_string($key) ? str_replace($checksums, '@checksum', $key) : $key] = $replace($item);
                }
                return $result;
            }
            return is_string($value) ? str_replace($checksums, '@checksum', $value) : $value;
        };
        return $replace($entry);
    }

    /**
     * The entries of $to that are new or differ from $from, and null for the removed ones.
     */
    private static function changes(array $from, array $to): array
    {
        $changes = [];
        foreach ($to as $key => $value) {
            if (!array_key_exists($key, $from) || $from[$key] !== $value) {
                $changes[$key] = $value;
            }
        }
        foreach ($from as $key => $_) {
            if (!array_key_exists($key, $to)) {
                $changes[$key] = null;
            }
        }
        return $changes;
    }

    private function processedFileRows(): array
    {
        $connection = GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionForTable('sys_file_processedfile');
        $rows = $connection->executeQuery('SELECT * FROM sys_file_processedfile ORDER BY uid')->fetchAllAssociative();
        return array_map(static function (array $row): array {
            unset($row['tstamp'], $row['crdate']);
            return $row;
        }, $rows);
    }

    /**
     * The processed files, the images of `typo3temp/` and the temporary files.
     */
    private function files(): array
    {
        $files = [];
        foreach (['fileadmin', 'typo3temp/assets', 'typo3temp/var/transient'] as $base) {
            $directory = $this->instancePath . '/' . $base;
            if (!is_dir($directory)) {
                continue;
            }
            $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($directory, \FilesystemIterator::SKIP_DOTS));
            foreach ($iterator as $file) {
                $relative = substr($file->getPathname(), strlen($this->instancePath) + 1);
                if (str_starts_with($relative, 'fileadmin/') && !str_contains($relative, '/_processed_/')) {
                    continue;
                }
                $files[$relative] = ['size' => $file->getSize(), 'sha1' => sha1_file($file->getPathname())];
            }
        }
        foreach (glob($this->instancePath . '/typo3temp/*') ?: [] as $file) {
            if (is_file($file)) {
                $files[substr($file, strlen($this->instancePath) + 1)] = ['size' => filesize($file), 'sha1' => sha1_file($file)];
            }
        }
        ksort($files, SORT_STRING);
        return $files;
    }

    private function normalize(mixed $data): mixed
    {
        if (is_array($data)) {
            $normalized = [];
            foreach ($data as $key => $value) {
                $normalized[is_string($key) ? $this->normalizeString($key) : $key] = $this->normalize($value);
            }
            return $normalized;
        }
        return is_string($data) ? $this->normalizeString($data) : $data;
    }

    /**
     * Instance and repository paths, unique ids, random and temporary file names, hashed names of
     * processed images of the instance and route tokens.
     */
    private function normalizeString(string $value): string
    {
        $value = str_replace($this->instancePath, '/instance', $value);
        $value = str_replace($this->root, '/repository', $value);
        $value = preg_replace('/[0-9a-f]{13}[0-9]\.[0-9]{8}\.tmp/', '@uniqid.tmp', $value) ?? $value;
        $value = preg_replace('/(?<![0-9a-f])[0-9a-f]{13}[0-9]{9}(?![0-9a-f])/', '@uniqid', $value) ?? $value;
        $value = preg_replace('/transient\/[0-9a-f]{32}/', 'transient/@random', $value) ?? $value;
        $value = preg_replace('/(fal-tempfile-|transient\/[A-Za-z_-]*?)[0-9]{5,}/', '$1@n', $value) ?? $value;
        if ($this->normalizeHashes) {
            $value = preg_replace('/\/instance\/typo3temp\/assets\/images\/[0-9a-f]{32}/', '/instance/typo3temp/assets/images/@hash', $value) ?? $value;
            $value = preg_replace('/^typo3temp\/assets\/images\/[0-9a-f]{32}/', 'typo3temp/assets/images/@hash', $value) ?? $value;
        }
        return preg_replace('/token=[0-9a-f]+/', 'token=@token', $value) ?? $value;
    }

    private function configuration(): array
    {
        $conf = $GLOBALS['TYPO3_CONF_VARS'];
        return [
            'BE' => [
                'fileDenyPattern' => $conf['BE']['fileDenyPattern'] ?? null,
                'fileadminDir' => $conf['BE']['fileadminDir'] ?? null,
            ],
            'SYS' => [
                'fileCreateMask' => $conf['SYS']['fileCreateMask'] ?? null,
                'folderCreateMask' => $conf['SYS']['folderCreateMask'] ?? null,
                'createGroup' => $conf['SYS']['createGroup'] ?? null,
                'UTF8filesystem' => $conf['SYS']['UTF8filesystem'] ?? null,
                'textfile_ext' => $conf['SYS']['textfile_ext'] ?? null,
                'mediafile_ext' => $conf['SYS']['mediafile_ext'] ?? null,
                'miscfile_ext' => $conf['SYS']['miscfile_ext'] ?? null,
                'FileInfo' => $conf['SYS']['FileInfo'] ?? null,
                'encryptionKey' => $conf['SYS']['encryptionKey'] ?? null,
            ],
            'GFX' => $conf['GFX'] ?? [],
            'varPath' => Environment::getVarPath(),
            'publicPath' => Environment::getPublicPath(),
        ];
    }

    private function database(): array
    {
        $connection = GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionByName('Default');
        $snapshot = [];
        foreach (['be_users', 'sys_file_storage', 'sys_file', 'sys_file_metadata', 'sys_refindex'] as $table) {
            $rows = $connection->executeQuery('SELECT * FROM ' . $connection->quoteIdentifier($table) . ' ORDER BY rowid')->fetchAllAssociative();
            if ($rows !== []) {
                $snapshot[$table] = $rows;
            }
        }
        $snapshot['sqlite_sequence'] = $connection->executeQuery('SELECT name, seq FROM sqlite_sequence ORDER BY name')->fetchAllAssociative();
        return $snapshot;
    }

    private function schema(): array
    {
        $connection = GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionByName('Default');
        return $connection->executeQuery(
            'SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE \'sqlite_%\' ORDER BY rowid'
        )->fetchFirstColumn();
    }

    private function effectiveTca(): array
    {
        $tca = $GLOBALS['TCA'];
        foreach (GeneralUtility::makeInstance(TcaSchemaFactory::class)->all() as $name => $schema) {
            if (isset($tca[$name])) {
                $tca[$name]['ctrl'] = $schema->getRawConfiguration();
            }
        }
        $strip = static function (array $configuration) use (&$strip): array {
            unset($configuration['label'], $configuration['description'], $configuration['icon'], $configuration['iconOverlay']);
            foreach ($configuration as $key => $value) {
                if (is_array($value)) {
                    $configuration[$key] = $strip($value);
                }
            }
            return $configuration;
        };
        foreach ($tca as $table => $definition) {
            foreach ($definition['columns'] ?? [] as $field => $column) {
                $tca[$table]['columns'][$field] = $strip($column);
            }
            unset($tca[$table]['ctrl']['iconfile'], $tca[$table]['ctrl']['typeicon_classes']);
        }
        return $tca;
    }
}
