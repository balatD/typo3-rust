<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use Psr\Http\Message\ResponseInterface;
use Psr\Http\Message\ServerRequestInterface;
use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Frontend\Http\Application;

require_once __DIR__ . '/FrontendLoginOracleTest.php';
require_once __DIR__ . '/ImageTools.php';

/**
 * Records files that are in no storage but in the fallback storage (uid 0): images of extensions ("EXT:…")
 * and paths below the public directory, in Fluid, content objects and links, with the index records and
 * processed files they leave behind, and the files that must not be reachable.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/ExtensionFilesOracleTest.php
 */
final class ExtensionFilesOracleTest extends FrontendLoginOracleTest
{
    use ImageTools;

    protected const FIXTURE = 'extension-files.json';

    private const PROCESSOR_PATH = '/tmp/typo3-extension-files-processor/';
    private const PUBLIC_FILES = 'EXT:rust_oracle_files/Resources/Public/';
    private const IMAGES = self::PUBLIC_FILES . 'Images/';
    private const MTIME = 1733300000;

    /** Files of the instance outside of storages. */
    private const FILES = [
        'uploads/upload.svg' => '<svg xmlns="http://www.w3.org/2000/svg" width="60" height="30"/>',
        'typo3temp/assets/images/generated.svg' => '<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20"/>',
        'typo3conf/hidden.php' => '<?php // no file for visitors',
        '.htsecret' => 'secret',
    ];

    protected array $testExtensionsToLoad = [
        'crates/frontend/oracle/Extensions/rust_oracle_login',
        'crates/frontend/oracle/Extensions/rust_oracle_files',
    ];

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]]],
        'GFX' => ['processor' => 'ImageMagick', 'processor_path' => self::PROCESSOR_PATH],
    ];

    private static function scenario(array $content, string $expected = '', array $configuration = [], array $sql = []): array
    {
        $lines = ['page >', 'page = PAGE', 'config.no_cache = 1'];
        foreach ($content as $index => $object) {
            foreach (explode("\n", $object) as $line) {
                $lines[] = 'page.' . (10 * ($index + 1)) . ($line[0] === '.' ? '' : ' = ') . $line;
            }
            $lines[] = 'page.' . (10 * ($index + 1)) . '.stdWrap.noTrimWrap = |[|]|';
        }
        return [[self::get_('/'), self::get_('/', ['time' => 5])], $configuration, $lines, $sql, [], $expected];
    }

    /** A template whose errors fail the request. */
    private static function fluid(string $template): string
    {
        return "FLUIDTEMPLATE\n.template = TEXT\n.template.value = " . $template;
    }

    private static function image(string $file, array $options = []): string
    {
        $lines = ['IMAGE', '.file = ' . $file];
        foreach ($options as $name => $value) {
            $lines[] = '.' . $name . ' = ' . $value;
        }
        return implode("\n", $lines);
    }

    public static function scenarios(): \Generator
    {
        $logo = self::IMAGES . 'logo.svg';
        $photo = self::IMAGES . 'photo.jpg';
        $tag = static fn(string $attributes): string => self::fluid('<f:image ' . $attributes . ' />');
        $url = static fn(string $arguments): string => self::fluid('<f:uri.image ' . $arguments . ' />');

        yield 'fluid: logo' => self::scenario([$tag('src="' . $logo . '"')], 'logo.svg');
        yield 'fluid: logo with sizes' => self::scenario([
            $tag('src="' . $logo . '" width="60" alt="Logo" title="Home" class="logo"'),
            $tag('src="' . $logo . '" height="20"'),
            $tag('src="' . $logo . '" width="30c" height="30c"'),
            $tag('src="' . $logo . '" maxWidth="50" maxHeight="10"'),
            $tag('src="' . $logo . '" absolute="1"'),
            $tag('src="' . $logo . '" crop="{x: 0, y: 0, width: 0.5, height: 1}"'),
            $url('src="' . $logo . '"'),
            $url('src="' . $logo . '" width="60"'),
            $url('src="' . $logo . '" absolute="1"'),
        ], 'logo.svg');
        yield 'fluid: pixels' => self::scenario([
            $tag('src="' . $photo . '"'),
            $tag('src="' . $photo . '" width="40"'),
            $tag('src="' . $photo . '" width="30c" height="20c"'),
            $tag('src="' . $photo . '" width="40" fileExtension="png"'),
            $url('src="' . $photo . '" maxWidth="50"'),
            $tag('src="' . self::IMAGES . 'icon.png" width="32"'),
            $tag('src="' . self::IMAGES . 'icon.webp" width="32"'),
        ], 'csm_photo');
        yield 'fluid: without a size' => self::scenario([$tag('src="' . self::IMAGES . 'unsized.svg"')], 'unsized.svg');
        yield 'fluid: sysext' => self::scenario([$tag('src="EXT:core/Resources/Public/Icons/Extension.svg"')], 'Extension.svg');
        yield 'fluid: paths of the instance' => self::scenario([
            $tag('src="fileadmin/logo.svg"'),
            $tag('src="/fileadmin/logo.svg"'),
            $tag('src="uploads/upload.svg"'),
            $tag('src="/uploads//./upload.svg"'),
            $tag('src="typo3temp/assets/images/generated.svg"'),
            $tag('src="typo3conf/ext/rust_oracle_files/Resources/Public/Images/logo.svg"'),
            $tag('src="0:/uploads/upload.svg"'),
            $tag('src="file:uploads/upload.svg"'),
        ], 'upload.svg');
        yield 'fluid: media' => self::scenario([
            "FLUIDTEMPLATE\n.dataProcessing.10 = files\n.dataProcessing.10.folders = 0:/uploads/\n.template = TEXT\n.template.value = <f:for each=\"{files}\" as=\"file\"><f:media file=\"{file}\" width=\"20\" /></f:for>",
        ], 'upload.svg');
        yield 'fluid: absolute reference prefix' => [
            [self::get_('/')], [],
            ['page >', 'page = PAGE', 'config.absRefPrefix = https://cdn.example/', 'page.10 = FLUIDTEMPLATE', 'page.10.template = TEXT', 'page.10.template.value = ' . '<f:image src="' . $logo . '" /><f:image src="' . $photo . '" width="40" />'],
            [], [], 'cdn.example',
        ];

        foreach ([
            'missing file' => self::IMAGES . 'missing.svg',
            'private file' => 'EXT:rust_oracle_files/Resources/Private/secret.svg',
            'file beside the public ones' => 'EXT:rust_oracle_files/Resources/outside.svg',
            'private file by a detour' => self::PUBLIC_FILES . '../Private/secret.svg',
            'public file by a detour' => self::PUBLIC_FILES . 'Images/../Images/logo.svg',
            'file outside of the extension' => self::PUBLIC_FILES . '../../../../../typo3conf/hidden.php',
            'encoded detour' => self::PUBLIC_FILES . '%2e%2e/Private/secret.svg',
            'unknown extension' => 'EXT:unknown/Resources/Public/logo.svg',
            'extension without a path' => 'EXT:rust_oracle_files',
            'nothing' => 'EXT:',
            'folder' => self::PUBLIC_FILES . 'Images/folder/',
            'text' => self::PUBLIC_FILES . 'notes.txt',
            'broken image' => self::IMAGES . 'broken.jpg',
            'name with a space' => self::IMAGES . 'my logo.svg',
            'address with a version' => $logo . '?v=1',
            'address with a fragment' => $logo . '#icon',
            'package' => 'PKG:typo3tests/rust-oracle-files:Resources/Public/Images/logo.svg',
            'lower case prefix' => 'ext:rust_oracle_files/Resources/Public/Images/logo.svg',
            'private path of the instance' => 'typo3conf/ext/rust_oracle_files/Resources/Private/secret.svg',
            'php file of the instance' => 'typo3conf/hidden.php',
            'file with a leading dot' => '.htsecret',
            'path above the instance' => '../../../../../../../../etc/passwd',
            'absolute path' => '/etc/passwd',
            'unknown path' => 'uploads/missing.svg',
            'folder of the instance' => 'uploads/',
            'address' => 'https://example.com/logo.svg',
        ] as $name => $file) {
            yield 'refused or not: fluid, ' . $name => self::scenario([$tag('src="' . $file . '"')]);
            yield 'refused or not: content object, ' . $name => self::scenario([self::image($file), self::image($file, ['file.width' => '20'])]);
        }

        yield 'content object: images' => self::scenario([
            self::image($logo),
            self::image($logo, ['file.width' => '60', 'altText' => 'Logo', 'params' => 'class="logo"', 'stdWrap.typolink.parameter' => '1']),
            self::image($photo),
            self::image($photo, ['file.maxW' => '40', 'titleText' => 'Photo']),
            self::image($photo, ['file.width' => '30c', 'file.height' => '20c', 'file.ext' => 'png']),
            self::image($photo, ['file.crop' => '10,10,40,40']),
            self::image($photo, ['file.width' => '40', 'file.params' => '-colorspace GRAY']),
            self::image('', ['file.import' => self::IMAGES, 'file.import.cObject' => 'TEXT', 'file.import.cObject.value' => 'icon.png', 'file.width' => '20']),
            self::image('uploads/upload.svg', ['file.width' => '20']),
        ], 'csm_photo');
        yield 'content object: addresses of images' => self::scenario([
            "IMG_RESOURCE\n.file = " . $logo,
            "IMG_RESOURCE\n.file = " . $photo . "\n.file.width = 40",
            "IMG_RESOURCE\n.file = " . $photo . "\n.file.width = 40\n.stdWrap.wrap = url(|)",
            "TEXT\n.data = getIndpEnv:TYPO3_SITE_PATH\n.stdWrap.append = IMG_RESOURCE\n.stdWrap.append.file = " . $logo,
            "TEXT\n.data = path:" . $logo,
        ], 'url(');
        foreach (['', '/', 'auto', 'https://cdn.example/', '/sub/'] as $prefix) {
            $paths = self::scenario([
                "TEXT\n.data = path:" . $logo,
                "TEXT\n.data = asset:" . $logo,
                "TEXT\n.data = path:uploads/upload.svg",
                "TEXT\n.data = asset:typo3temp/assets/images/generated.svg",
                "TEXT\n.data = path:fileadmin/logo.svg",
                "TEXT\n.data = asset:fileadmin/logo.svg",
                "TEXT\n.data = path:/fileadmin/logo.svg",
                "TEXT\n.data = path:/fileadmin/missing.svg",
                "TEXT\n.data = asset:FAL:1:/logo.svg",
                "TEXT\n.data = path:FAL:1:/missing.svg",
                "TEXT\n.data = path:FAL:0:/uploads/upload.svg",
                "TEXT\n.data = path:FAL:1:/",
                "TEXT\n.data = path:FAL:99:/logo.svg",
                "TEXT\n.data = path:fileadmin/../typo3conf/hidden.php",
                "TEXT\n.data = path:EXT:rust_oracle_files/Resources/Private/secret.svg // path:" . $photo,
                "TEXT\n.data = path:" . self::IMAGES . "missing.svg",
                "TEXT\n.data = asset:" . self::IMAGES . "missing.svg",
                "TEXT\n.data = path:https://example.com/logo.svg?a=b",
                "TEXT\n.data = path:typo3conf/hidden.php",
                "TEXT\n.data = path:../../etc/passwd",
            ], 'logo.svg');
            $paths[2][] = 'config.absRefPrefix = ' . $prefix;
            yield 'content object: paths with the prefix "' . $prefix . '"' => $paths;
        }
        yield 'content object: paths of a storage that is not public' => self::scenario([
            "TEXT\n.data = path:fileadmin/logo.svg",
            "TEXT\n.data = asset:FAL:1:/logo.svg",
            self::image('fileadmin/logo.svg'),
        ], 'eID=dumpFile', [], ['UPDATE sys_file_storage SET is_public = 0 WHERE uid = 1']);
        yield 'content object: lists of files' => self::scenario([
            "FILES\n.folders = 0:/uploads/\n.renderObj = TEXT\n.renderObj.data = file:current:publicUrl\n.renderObj.wrap = <|>",
            "FILES\n.folders = 0:/typo3conf/ext/rust_oracle_files/Resources/Public/Images/\n.renderObj = IMAGE\n.renderObj.file.import.data = file:current:uid\n.renderObj.file.width = 20",
        ], 'upload.svg');
        yield 'links' => self::scenario([
            "TEXT\n.value = Link\n.typolink.parameter = " . $logo,
            "TEXT\n.value = Link\n.typolink.parameter = uploads/upload.svg",
            "TEXT\n.value = Link\n.typolink.parameter = t3://file?identifier=0:/uploads/upload.svg",
            "TEXT\n.value = Link\n.typolink.parameter = t3://file?identifier=" . $logo,
            "TEXT\n.value = Link\n.typolink.parameter = file:" . $logo,
            "TEXT\n.value = Link\n.typolink.parameter = EXT:rust_oracle_files/Resources/Private/secret.svg",
            "TEXT\n.value = Link\n.typolink.parameter = typo3conf/hidden.php",
        ], 'Link');

        $all = [$tag('src="' . $logo . '" width="60"'), $tag('src="' . $photo . '" width="40"'), self::image($photo, ['file.width' => '40']), self::image($logo, ['file.width' => '20'])];
        yield 'without an image library' => self::scenario($all, 'photo.jpg', ['GFX' => ['processor_enabled' => false]]);
        yield 'without an image library at its path' => self::scenario($all, '', ['GFX' => ['processor_path' => '/nowhere/']]);
        yield 'without versions of images' => self::scenario($all, '', ['GFX' => ['imagefile_ext' => 'gif']]);
        yield 'indexed before with other contents' => self::scenario([$all[1], $all[2]], 'csm_photo', [], [
            "INSERT INTO sys_file (uid, pid, storage, type, identifier, identifier_hash, folder_hash, extension, mime_type, name, sha1, size, tstamp) VALUES (3, 0, 0, '2', '/typo3conf/ext/rust_oracle_files/Resources/Public/Images/photo.jpg', '" . sha1('/typo3conf/ext/rust_oracle_files/Resources/Public/Images/photo.jpg') . "', '" . sha1('/typo3conf/ext/rust_oracle_files/Resources/Public/Images') . "', 'jpg', 'image/jpeg', 'photo.jpg', 'old', 1, 1)",
        ]);
    }

    protected function setUp(): void
    {
        parent::setUp();
        foreach (new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator(__DIR__ . '/Extensions/rust_oracle_files', \FilesystemIterator::SKIP_DOTS)) as $file) {
            touch($file->getPathname(), self::MTIME);
        }
        clearstatcache();
    }

    protected function provideFiles(): void
    {
        $this->createWrappers(self::PROCESSOR_PATH);
        foreach (['/typo3temp/assets/_processed_', '/typo3temp/assets/images'] as $directory) {
            GeneralUtility::rmdir($this->instancePath . $directory, true);
        }
        foreach (self::FILES + ['fileadmin/logo.svg' => self::FILES['uploads/upload.svg']] as $name => $content) {
            $path = $this->instancePath . '/' . $name;
            GeneralUtility::mkdir_deep(dirname($path));
            file_put_contents($path, $content);
            touch($path, self::MTIME);
        }
    }

    protected function providedFiles(): array
    {
        $files = [];
        foreach (self::FILES + ['fileadmin/logo.svg' => self::FILES['uploads/upload.svg']] as $name => $content) {
            $files[$name] = ['content' => base64_encode($content), 'mtime' => self::MTIME];
        }
        return ['files' => $files, 'executions' => $this->executions(self::PROCESSOR_PATH)];
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['mtime'] = self::MTIME;
        $icon = rtrim(ORIGINAL_ROOT, '/') . '/typo3/sysext/core/Resources/Public/Icons/Extension.svg';
        $environment['mtimes'][$icon] = filemtime($icon);
        $environment['confVars']['GFX'] = $GLOBALS['TYPO3_CONF_VARS']['GFX'];
        return $environment;
    }

    protected function observedTables(): array
    {
        $rows = fn(string $table): array => $this->connection()->executeQuery('SELECT * FROM ' . $table . ' ORDER BY uid')->fetchAllAssociative();
        $processed = [];
        $directory = $this->instancePath . '/typo3temp/assets/_processed_';
        if (is_dir($directory)) {
            foreach (new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($directory, \FilesystemIterator::SKIP_DOTS)) as $file) {
                $processed[] = substr($file->getPathname(), strlen($directory) + 1) . ' ' . sha1_file($file->getPathname());
            }
            sort($processed);
        }
        return parent::observedTables() + [
            // A request may write in several seconds, and files are as old as the recording
            'sys_file' => array_map(static fn(array $file): array => [
                'creation_date' => null,
                'tstamp' => $file['tstamp'] > self::MTIME ? 'now' : $file['tstamp'],
                'last_indexed' => $file['last_indexed'] > self::MTIME ? 'now' : $file['last_indexed'],
            ] + $file, $rows('sys_file')),
            'sys_file_metadata' => $rows('sys_file_metadata'),
            'sys_file_processedfile' => $rows('sys_file_processedfile'),
            'processed' => $processed,
        ];
    }

    /**
     * The tests run on the command line, where the address of a stored file gets its prefix twice.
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
        try {
            return parent::handle($application, $request);
        } finally {
            $initialize(true);
        }
    }

    protected function assertRecorded(array $steps): void
    {
        foreach ($steps as $step) {
            self::assertStringContainsString($this->expected, $step['response']['body']);
        }
    }
}
