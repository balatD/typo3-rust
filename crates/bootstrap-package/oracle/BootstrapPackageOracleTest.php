<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\Framework\Frontend\InternalRequest;

require_once __DIR__ . '/../../frontend/oracle/ContentRenderingOracleTest.php';

// The autoloader of the repository does not know the classes of the extension.
spl_autoload_register(static function (string $class): void {
    $prefix = 'BK2K\\BootstrapPackage\\';
    $file = __DIR__ . '/../../../var/oracle/bootstrap_package/Classes/' . str_replace('\\', '/', substr($class, strlen($prefix))) . '.php';
    if (str_starts_with($class, $prefix) && is_file($file)) {
        require $file;
    }
});

/**
 * Records the data processors and ViewHelpers of bootstrap_package with the files and records of the test for
 * content elements, also with values nobody expects.
 *
 * The original has to be in var/oracle/bootstrap_package: version 16.0.1 of
 * https://github.com/benjaminkott/bootstrap_package
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/bootstrap-package/oracle/BootstrapPackageOracleTest.php
 */
final class BootstrapPackageOracleTest extends ContentRenderingOracleTest
{
    use ImageTools;

    protected const FIXTURE = __DIR__ . '/../tests/fixtures/bootstrap-package.json';

    protected const FILES = parent::FILES + [
        'documents/table.csv' => ['content' => "a,b,\"c, d\"\n1,\"<b>2</b>\"\n\n'x';y<br>z,\"\"\"q\"\"\"\n"],
        'documents/semi "quoted" & more.csv' => ['content' => "a;b\n'c;d';e"],
        'images/plain.svg' => ['content' => '<?xml version="1.0" encoding="utf-8"?><!-- c --><svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" class="old" width="5" viewBox="0 0 10 10"><title>A &amp; B</title><g xlink:href="#a"><path d="M0 0"/><text></text></g></svg>'],
        'images/hostile.svg' => ['content' => "<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"><script>alert(1)</script ><SCRIPT type='x'>\nalert(2)\n</SCRIPT><script/><a href=\"javascript:alert(3)\">x</a><![CDATA[<b>]]></svg>"],
        'images/broken.svg' => ['content' => '<svg><g></svg>'],
        'images/empty.svg' => ['content' => '<script>alert(1)</script>'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'seo', 'rte_ckeditor', 'extensionmanager', 'form', 'install', 'filelist'];
    protected array $testExtensionsToLoad = [
        'crates/frontend/oracle/Extensions/rust_oracle_content',
        'crates/bootstrap-package/oracle/Extensions/rust_oracle_scss',
        'var/oracle/bootstrap_package',
    ];

    protected array $configurationToUseInTestInstance = [
        'FE' => ['cacheHash' => ['excludedParameters' => ['^paginate', 'foo', 'a', '^b']]],
        'GFX' => ['processor' => 'ImageMagick', 'processor_path' => self::PROCESSOR_PATH],
    ];

    private const BASE = 'https://website.local/storage/media';
    private const ICONS = 'EXT:bootstrap_package/Resources/Public/Images/Icons/';
    private const JSON = ' -> f:format.json() -> f:format.raw()}';

    /** A page with a template and the settings of its data processors. */
    private static function page(string $template, array $settings = [], string $query = ''): array
    {
        return [
            array_merge(['page.10 = FLUIDTEMPLATE', 'page.10.template = TEXT', 'page.10.template.value = ' . $template], array_map(static fn(string $line): string => 'page.10.' . $line, $settings)),
            $query,
        ];
    }

    /** The template for a content element, with its files as {files} and the first one as {file}. */
    private static function element(int $uid, string $template, string $field = 'assets', array $settings = []): array
    {
        $settings = array_merge([
            'template = TEXT', 'template.value = <f:variable name="file" value="{files.0}" />' . $template,
            'dataProcessing.1 = files', 'dataProcessing.1.references.fieldName = ' . $field,
        ], $settings);
        return [array_merge(
            ['page.10 = RECORDS', 'page.10.tables = tt_content', 'page.10.source = ' . $uid, 'page.10.conf.tt_content = FLUIDTEMPLATE'],
            array_map(static fn(string $line): string => 'page.10.conf.tt_content.' . $line, $settings),
        ), ''];
    }

    private static function processor(string $name, array $settings, string $show, array $before = []): array
    {
        $lines = [...$before, 'dataProcessing.10 = BK2K\\BootstrapPackage\\DataProcessing\\' . $name];
        foreach ($settings as $setting) {
            $lines[] = 'dataProcessing.10.' . $setting;
        }
        return self::page('{' . $show . self::JSON, $lines);
    }

    /** A page with an SCSS file and the constants for its variables. */
    private static function stylesheet(string $name, array $variables = [], array $settings = []): array
    {
        $prefix = 'plugin.bootstrap_package.settings.scss.';
        $constants = [];
        foreach ($variables as $variable => $value) {
            $constants[] = $prefix . $variable . ' = ' . $value;
        }
        return [[
            'config.disableAllHeaderCode = 0', 'config.disableCanonical = 1', 'page.includeCSS.a = EXT:rust_oracle_scss/Resources/Public/Scss/' . $name . '.scss', 'page.includeCSS.a.media = print',
            'plugin.tx_bootstrappackage.settings.overrideParserVariables = 1', ...$settings,
        ], '', $constants];
    }

    private static function stylesheets(): \Generator
    {
        yield 'scss: defaults' => self::stylesheet('variables');
        yield 'scss: values' => self::stylesheet('variables', ['primary' => 'red', 'font' => '"Times", serif', 'sizes' => '(a: 1px, b: 2em)', 'gap' => '3px', 'empty' => '', 'unknown' => 'x']);
        yield 'scss: values that need others' => self::stylesheet('variables', ['link' => 'lighten($primary, 5%)', 'link-hover' => '$link', 'wide' => 'twice(10px) + 1px', 'font' => '"#{$google-webfont}", serif', 'enable' => 'false', 'disable' => 'false']);
        yield 'scss: hostile values' => self::stylesheet('variables', ['empty' => 'x; } body { display: none', 'google-webfont' => 'a}b{c:d', 'gap' => '1px /* '  ]);
        yield 'scss: font' => self::stylesheet('variables', [], ['CONSTANTS page.theme.googleFont.enable = 1', 'CONSTANTS page.theme.googleFont.font = Open Sans']);
        yield 'scss: font that is off' => self::stylesheet('variables', [], ['CONSTANTS page.theme.googleFont.enable = 0', 'CONSTANTS page.theme.googleFont.font = Open Sans']);
        yield 'scss: without values' => self::stylesheet('variables', ['primary' => 'red'], ['plugin.tx_bootstrappackage.settings.overrideParserVariables = 0']);
        foreach (['language', 'imports', 'urls', 'error', 'missing', 'outside'] as $name) {
            yield 'scss: ' . $name => self::stylesheet($name);
        }
        yield 'scss: missing file' => self::stylesheet('no-such-file');
        yield 'scss: library and CSS file' => self::stylesheet('variables', [], ['page.includeCSSLibs.b = EXT:rust_oracle_scss/Resources/Public/Scss/urls.scss', 'page.includeCSS.c = EXT:rust_oracle_scss/Resources/Public/Scss/own.css']);
    }

    public static function scenarios(): \Generator
    {
        foreach (self::all() as $name => $scenario) {
            yield $name => [json_encode($scenario, JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE)];
        }
    }

    private static function all(): \Generator
    {
        yield from self::stylesheets();

        // Texts
        yield 'explode' => self::page('<bk2k:explode data="a, b ,,c" delimiter=","><f:for each="{items}" as="item">[{item}]</f:for></bk2k:explode>|{items' . self::JSON
            . '|<bk2k:explode as="own">x{f:constant(name: \'PHP_EOL\')}y</bk2k:explode>{own' . self::JSON . '|<bk2k:explode data="" as="none" />{none' . self::JSON
            . '|<bk2k:explode data="<b>, &amp;" delimiter=","></bk2k:explode>{items' . self::JSON);
        yield 'explode: no text' => self::page('<bk2k:explode data="{0: 1}" />');
        yield 'explode: empty delimiter' => self::page('<bk2k:explode data="a" delimiter="" />');
        yield 'implode' => self::page('<bk2k:implode data="{0: \'<a>\', 1: 2, 2: 1.5, 3: \'\'}" />|<bk2k:implode data="{0: 1, 1: 2}" delimiter="<br>" />|<bk2k:implode data="{0: 1, 1: 2}" as="all">[{all}]</bk2k:implode>{all}|<bk2k:implode data="{0: 3, 1: 4}" as="all" />{all}|<bk2k:implode>text</bk2k:implode>|<bk2k:implode>{0: 5, 1: 6}</bk2k:implode>|{texts -> bk2k:implode()}');
        foreach (['my_element_name', 'HTMLElement2Name', 'XMLHttpRequest', 'ABC', 'a', 'x-y z9Q', 'Ünïcode Name', 'abc1Def', '_a__b_', 'bootstrap_package_IMAGE', "two\tWords", 'A1B2c3', '<b>Bold', 'ABCd EF'] as $index => $text) {
            yield 'case ' . $index => self::page('{text -> bk2k:format.upperCamelCase()}|{text -> bk2k:format.lowercaseDashed()}', ['variables.text = TEXT', 'variables.text.value = ' . $text]);
        }
        yield 'constants' => self::page('<bk2k:typoScript.constant constant="page.a" />|<bk2k:typoScript.constant constant="page.nested.b" />|<bk2k:typoScript.constant constant="page.nested" />|<bk2k:typoScript.constant constant="missing" />|<bk2k:typoScript.constant />');

        // External media
        foreach ([
            'https://www.youtube.com/watch?v=dQw4w9WgXcQ', 'http://youtu.be/dQw4w9WgXcQ?t=10&x=1', '//youtube.com/embed/dQw4w9WgXcQ', 'www.youtube.com/v/dQw4w9WgXcQ&a=b',
            'youtube.com/watch?list=x&v=dQw4w9WgXcQ&start=5', 'https://m.youtube.com/watch?v=dQw4w9WgXcQ', 'https://www.youtube.com/user/x/dQw4w9WgXcQ', 'https://youtube.com/watch?v=short',
            'https://vimeo.com/143018597', 'https://player.vimeo.com/video/143018597', 'http://vimeo.com/channels/staffpicks/123#456', 'https://vimeo.com/123?x=1', 'https://vimeo.com/123abc', ' http://vimeo.com/143018597 ',
            'https://example.com/youtube.com/watch?v=dQw4w9WgXcQ', 'https://youtube.example.com/embed/dQw4w9WgXcQ', 'https://vimeo.evil.test/1', 'javascript:alert(1)//youtube.com/embed/dQw4w9WgXcQ',
            'https://youtu.be/dQw4w9WgXcQ"onload="alert(1)', 'https://youtu.be/<script>abc', 'https://YOUTUBE.com/embed/dQw4w9WgXcQ', 'youtu.be', 'https://', 'https://user@youtube.com:80/embed/dQw4w9WgXcQ', 'x',
            'https://www.youtube.com/embed/dQw4w9WgXcQäö', 'https://myvimeo.com/1', 'https://my.vimeo.com/2',
        ] as $index => $url) {
            yield 'external media ' . $index => self::page('<bk2k:externalMedia url="{url}" title=" A <b> & \' " class="{url}" referrerpolicy="strict-origin">[{externalMedia -> f:format.raw()}]</bk2k:externalMedia>{externalMedia}', ['variables.url = TEXT', 'variables.url.value = ' . $url]);
        }
        yield 'external media: space' => self::page('<bk2k:externalMedia url=" http://vimeo.com/143018597 ">[{externalMedia -> f:format.raw()}]</bk2k:externalMedia><bk2k:externalMedia url=" https://vimeo.com/143018597 ">[{externalMedia -> f:format.raw()}]</bk2k:externalMedia>');
        yield 'external media: nothing' => self::page('<bk2k:externalMedia>[{externalMedia}]</bk2k:externalMedia><bk2k:externalMedia url="">[{externalMedia}]</bk2k:externalMedia><bk2k:externalMedia url="https://vimeo.com/1" title=" " class="">[{externalMedia -> f:format.raw()}]</bk2k:externalMedia>');

        // Image variants
        foreach ([
            '', 'multiplier="{default: 0.5, large: \'0.333\', none: 2, small: 0, medium: \'x\', xlarge: -1}"', 'gutters="{default: 40, large: \'20.5\', small: \'\', medium: -5}"',
            'corrections="{default: 10, large: \'2.5\', small: \'3\', medium: 0}"', 'aspectRatio="1.5"', 'aspectRatio="0"', 'aspectRatio="-2"',
            'multiplier="{default: 0.5}" gutters="{default: 40}" corrections="{default: 1}" aspectRatio="{f:if(condition: 1, then: \'1.3333\')}"',
            'variants="{a: {width: \'100.7\', breakpoint: \'x\', aspectRatio: \'1.7777\', other: 1}, b: {breakpoint: 5}, c: 7, d: {width: 0}, e: {width: 30, sizes: {}}}"',
            'variants="{a: {width: 100, sizes: {1x: {multiplier: 1}, 2x: {multiplier: 2}, \'1.5x\': {multiplier: \'1.5\'}, 3: {multiplier: 3}, \'0.5x\': {multiplier: 1}, \'1.25x\': {multiplier: 1}, \'4x\': {multiplier: 0}, \'5x\': {other: 1}, \'10x\': {multiplier: \'10\'}}}}"',
            'variants="{}"', 'variants="{0: {width: 5}}" multiplier="{0: 3}"',
        ] as $index => $arguments) {
            yield 'image variants ' . $index => self::page('[<bk2k:data.imageVariants as="v" ' . $arguments . ' />]{v' . self::JSON);
        }

        // SVG
        foreach ([
            'src="fileadmin/images/plain.svg"', 'src="fileadmin/images/plain.svg" class="a &quot;b&quot; <c> &amp;" width="20" height="0"', 'src="fileadmin/images/plain.svg" class="" width="abc" height="12px"',
            'src="fileadmin/images/hostile.svg" class="x"', 'src="fileadmin/images/broken.svg"', 'src="fileadmin/images/empty.svg"', 'src="fileadmin/images/logo.png"', 'src="' . self::ICONS . 'none.svg"',
            'src="1:/images/plain.svg"', 'src="fileadmin/images/missing.svg"', 'src="/etc/passwd"', 'src="' . self::ICONS . '../../../../../../../../../etc/passwd"', 'src="fileadmin/images"', '',
        ] as $index => $arguments) {
            yield 'inline svg ' . $index => self::page('[<bk2k:inlineSvg ' . $arguments . ' />]');
        }
        $icon = '{icon.identifier}|{icon.name}|{icon.previewImage}|{icon.width}|{icon.height}|{icon.src}|<f:if condition="{icon}"><bk2k:icon icon="{icon}" />|<bk2k:icon icon="{icon}" width="30" />|<bk2k:icon icon="{icon}" height="7" />|{icon.width}</f:if>';
        foreach ([
            ['iconSet = ' . self::ICONS . 'Ionicons/', 'iconIdentifier = ' . self::ICONS . 'Ionicons/minus.svg'],
            ['iconSet = ' . self::ICONS . 'Ionicons/', 'iconIdentifier = ' . self::ICONS . 'Ionicons/missing.svg'],
            ['iconSet = ' . self::ICONS . 'Glyphicons/', 'iconIdentifier = ' . self::ICONS . 'Ionicons/minus.svg'],
            ['iconSet = ' . self::ICONS . 'Ionicons/', 'iconIdentifier = ' . self::ICONS . 'Ionicons/../none.svg'],
            ['iconSet = ' . self::ICONS, 'iconIdentifier = ' . self::ICONS . 'none.svg'],
            ['iconSet = fileadmin/images/', 'iconIdentifier = fileadmin/images/plain.svg'],
            ['iconSet = ' . self::ICONS . 'Ionicons/'], ['iconIdentifier = x'], [], ['as = own'],
        ] as $index => $settings) {
            yield 'icons ' . $index => self::page('[' . $icon . ']{own}', ['dataProcessing.10 = BK2K\\BootstrapPackage\\DataProcessing\\IconsDataProcessor', ...array_map(static fn(string $line): string => 'dataProcessing.10.' . $line, $settings)]);
        }
        yield 'icons: file' => self::element(302, $icon, 'assets', ['dataProcessing.10 = BK2K\\BootstrapPackage\\DataProcessing\\IconsDataProcessor', 'dataProcessing.10.iconFileFieldName = assets']);
        yield 'icons: no file' => self::element(302, '[{icon.identifier}]', 'assets', ['dataProcessing.10 = BK2K\\BootstrapPackage\\DataProcessing\\IconsDataProcessor', 'dataProcessing.10.iconFileFieldName = media']);

        // Files
        $kinds = '<f:for each="{files}" as="f">{f.name}: {f:if(condition: \'{f -> bk2k:file.isImage()}\', then: \'image\')} {f:if(condition: \'{f -> bk2k:file.isMedia()}\', then: \'media\')} {f:if(condition: \'{f -> bk2k:file.isAudio()}\', then: \'audio\')} {f:if(condition: \'{f -> bk2k:file.isOnlineMedia()}\', then: \'online\')};</f:for>';
        yield 'kinds of files' => self::element(311, $kinds . '[{data -> bk2k:file.isImage()}][{data.header -> bk2k:file.isMedia()}]');
        yield 'kinds of images' => self::element(301, $kinds);
        yield 'kinds of downloads' => self::element(334, $kinds, 'media');
        yield 'fal' => self::element(301, '<bk2k:fal data="{data}" field="assets"><f:for each="{items}" as="i">{i.uid} {i.name};</f:for></bk2k:fal>[{items}]<bk2k:fal data="{data}" field="missing" as="own">[{own}]</bk2k:fal><bk2k:fal data="{uid: 312, assets: 1}" field="assets" as="own"><f:for each="{own}" as="i">{i.uid} </f:for></bk2k:fal><bk2k:fal data="{uid: 301, _LOCALIZED_UID: 1301, assets: 1}" field="assets"><f:for each="{items}" as="i">{i.uid} </f:for></bk2k:fal><bk2k:fal data="{uid: 1, assets: 1}" field="assets" table="unknown">{items -> f:count()}</bk2k:fal>');
        yield 'lightbox' => self::element(301, '<bk2k:link.lightbox image="{file}" lightbox-title="A <b>" lightbox-alt="" lightbox-caption="{data.header}" caption="x" maxWidth="200" class="c" data="{x: 1}" target="_blank">T &amp; <b>x</b></bk2k:link.lightbox>|<bk2k:link.lightbox image="{files.1}" width="50c" height="40c" absolute="1" />');
        yield 'lightbox: crop' => self::element(303, '<bk2k:link.lightbox image="{file}" maxWidth="100">a</bk2k:link.lightbox>|<bk2k:link.lightbox image="{file}" crop="false" maxWidth="100">b</bk2k:link.lightbox>|<bk2k:link.lightbox image="{file}" cropVariant="other" maxWidth="100">c</bk2k:link.lightbox>');
        yield 'lightbox: no image' => self::element(301, '<bk2k:link.lightbox image="{data}">a</bk2k:link.lightbox>');
        yield 'image info' => self::element(301, '<f:variable name="u"><f:uri.image image="{file}" maxWidth="100" /></f:variable>{u}|{bk2k:data.imageInfo(src: u, property: \'width\')}|{bk2k:data.imageInfo(src: u, property: \'height\')}|{bk2k:data.imageInfo(src: u, property: \'type\')}|{bk2k:data.imageInfo(src: u, property: \'origFile\')}|{bk2k:data.imageInfo(src: \'other\', property: \'width\')}');
        yield 'image info: unknown property' => self::page('{bk2k:data.imageInfo(src: \'a\', property: \'size\')}');

        // Frames
        yield 'frame' => self::page('<bk2k:frame id="c1">Content <b>x</b></bk2k:frame>');
        yield 'frame: arguments' => self::page('<bk2k:frame id="c1" frameClass=" ruler " type="text" size="large" height="high" layout="embedded" backgroundColor="dark" spaceBefore="small" spaceAfter="" options="a, ,b " frameAttributes="{class: \'own  two\', DATA-x: \'<y>\', empty: \'\', title: \'a &quot;b&quot;\'}" backgroundImage="fileadmin/images/team.jpg" backgroundImageOptions="{behaviour: \'fixed\', parallax: 1, fade: \'1\', filter: \'blur\'}" variants="{default: {width: 100}}">x</bk2k:frame>');
        yield 'frame: none' => self::page('<bk2k:frame id="c1" frameClass="none" spaceBefore="large" spaceAfter="small" options="{0: \'x\'}">Content</bk2k:frame>');
        yield 'frame: hostile' => self::page('<bk2k:frame id="{x}" frameClass="{x}" type="{x}" backgroundColor="{x}" options="{x}" backgroundImage="{path}" backgroundImageOptions="{behaviour: x, filter: x}">{x}</bk2k:frame>', ['variables.x = TEXT', 'variables.x.value = "><script>alert(1)</script>', 'variables.path = TEXT', 'variables.path.value = ../../../../../../etc/passwd']);
        yield 'frame: background' => self::element(301, '<bk2k:frame id="c{data.uid}" backgroundImage="{file}" backgroundImageOptions="{filter: \' \'}">x</bk2k:frame>');
        yield 'frame: own templates' => [[...self::page('<bk2k:frame id="c1">Content</bk2k:frame>')[0], 'plugin.tx_bootstrappackage.view.templateRootPaths.10 = EXT:rust_oracle_content/Resources/Private/Bootstrap//', 'plugin.tx_bootstrappackage.view.partialRootPaths.10 = EXT:missing/'], ''];

        $settings = [];
        foreach (['siteSetting("own.a", "x") == "1"', 'siteSetting("own.flag", false) == true', 'siteSetting("own.missing", "x") == "x"', 'siteSetting("own.missing") == null', 'siteSetting("own", "x") == "x"', 'siteSetting("own.off", true) == true'] as $index => $condition) {
            array_push($settings, '[' . $condition . ']', 'page.' . $index . ' = TEXT', 'page.' . $index . '.value = (' . $index . ')', '[global]');
        }
        yield 'site settings' => [$settings, ''];

        // Pagination
        $list = 'objects="{0: \'a\', 1: \'b\', 2: \'c\', 3: \'d\', 4: \'e\', 5: \'f\', 6: \'g\'}"';
        $items = '<f:for each="{paginator.paginatedItems}" as="i">{i} </f:for>{paginator.currentPageNumber}/{paginator.numberOfPages}';
        foreach ([
            '', '?paginate[id]=p&paginate[page]=2', '?paginate[id]=p&paginate[page]=99', '?paginate[id]=p&paginate[page]=-3', '?paginate[id]=p&paginate[page]=abc', '?paginate[id]=other&paginate[page]=2',
            '?paginate[id]=p&paginate[page]=2&a=<b>&b[c]=1&paginate[x]="><script>', '?paginate[id]=p&paginate[page]=99999999999999999999', '?paginate[page]=2',
        ] as $index => $query) {
            yield 'paginate ' . $index => self::page('<bk2k:data.paginate id="p" ' . $list . ' configuration="{itemsPerPage: 2, insertAbove: 1, insertBelow: true, section: \'c1\', unknown: 1}">' . $items . '</bk2k:data.paginate>{paginator}', [], $query);
        }
        yield 'paginate: own template' => [[...self::page('<bk2k:data.paginate id="p" ' . $list . ' configuration="{itemsPerPage: 2, unknown: 1}">x</bk2k:data.paginate>')[0], 'plugin.tx_bootstrappackage.view.templateRootPaths.10 = EXT:rust_oracle_content/Resources/Private/Bootstrap/'], ''];
        yield 'paginate: above' => self::page('<bk2k:data.paginate id="a b&c" ' . $list . ' configuration="{itemsPerPage: \'3\', insertAbove: true, insertBelow: false}">' . $items . '</bk2k:data.paginate>');
        yield 'paginate: one page' => self::page('<bk2k:data.paginate id="p" ' . $list . '>' . $items . '</bk2k:data.paginate>');
        yield 'paginate: no items' => self::page('<bk2k:data.paginate id="p" objects="{}">' . $items . '</bk2k:data.paginate>');
        yield 'paginate: a text' => self::page('<bk2k:data.paginate id="p" objects="text">x</bk2k:data.paginate>');
        yield 'paginate: a file' => self::element(301, '<bk2k:data.paginate id="p" objects="{file}">x</bk2k:data.paginate>');
        yield 'paginate: nothing per page' => self::page('<bk2k:data.paginate id="p" ' . $list . ' configuration="{itemsPerPage: 0}">x</bk2k:data.paginate>');
        yield 'paginate: list as id' => self::page('<bk2k:data.paginate id="p" ' . $list . ' configuration="{itemsPerPage: 2}">' . $items . '</bk2k:data.paginate>', [], '?paginate=p');
        yield 'link: paginate' => self::page('<bk2k:link.paginate paginationId="a &amp; b" paginationPage="3" section="x&quot;y" class="c" title="<t>">3 <b>x</b></bk2k:link.paginate>|<bk2k:link.paginate paginationId="p" paginationPage="1">1</bk2k:link.paginate>|<bk2k:link.paginate paginationId="p" paginationPage="-1" />', [], '?foo=1&paginate[id]=x&paginate[page]=5');

        // Data processors
        yield 'array' => self::processor('ArrayProcessor', ['data.a = 1', 'data.b.field = title', 'data.c = ', 'data.d = x', 'data.d.wrap = <|>'], 'staticData');
        yield 'array: number as key' => self::processor('ArrayProcessor', ['data.a = 1', 'data.5 = five'], 'staticData');
        yield 'array: name' => self::processor('ArrayProcessor', ['data.a = 1', 'as = own'], 'own');
        yield 'array: nothing' => self::processor('ArrayProcessor', [], 'staticData');
        yield 'constants processor' => self::processor('ConstantsProcessor', [], 'constants');
        yield 'constants processor: key' => self::processor('ConstantsProcessor', ['key = page.nested', 'as.field = title'], 'Media');
        yield 'constants processor: unknown key' => self::processor('ConstantsProcessor', ['key = nothing'], 'constants');
        yield 'skiplinks' => self::processor('SkiplinkProcessor', [
            'entries.10.label = <a>', 'entries.10.section = main', 'entries.20.label = b', 'entries.20.section = nav', 'entries.20.priority = 5', 'entries.30.label = c', 'entries.30.section = x', 'entries.30.priority = 5abc',
            'entries.40.label =', 'entries.40.section = y', 'entries.text = text', 'entries.60.label = d', 'entries.60.section = z', 'entries.60.priority = -1',
        ], 'skiplinks');
        yield 'skiplinks: number as key' => self::processor('SkiplinkProcessor', ['entries.50 = text'], 'skiplinks');
        yield 'skiplinks: name' => self::processor('SkiplinkProcessor', ['as = own'], 'own');
        $csv = '<f:for each="{own}" as="t">{t.file.name}|{t.table' . self::JSON . '|{t.bodytext}</f:for>';
        foreach (['', 'fieldDelimiter = ;', 'maximumColumns = 2', 'maximumColumns = 9', "fieldEnclosure = '"] as $index => $setting) {
            yield 'csv ' . $index => self::page($csv, ['dataProcessing.10 = BK2K\\BootstrapPackage\\DataProcessing\\CsvFileProcessor', 'dataProcessing.10.references = 900,1,901', 'dataProcessing.10.as = own', 'dataProcessing.10.' . ($setting ?: 'x = 1')]);
        }
        yield 'csv: files' => self::page('{files -> f:count()}<f:for each="{files}" as="f">{f.name}{f.table' . self::JSON . '</f:for>', ['dataProcessing.10 = BK2K\\BootstrapPackage\\DataProcessing\\CsvFileProcessor', 'dataProcessing.10.files = 12,1']);
        yield 'csv: delimiter' => self::page('x', ['dataProcessing.10 = BK2K\\BootstrapPackage\\DataProcessing\\CsvFileProcessor', 'dataProcessing.10.references = 900', 'dataProcessing.10.fieldDelimiter = ::']);
        foreach (['x = 1', 'predefinedList = media', 'predefinedList = text', 'predefinedList = ../x', 'allowedFileExtensions = PNG, png', "allowedFileExtensions = pdf ,txt,'", 'variableName = data', 'variableName = nothing'] as $index => $setting) {
            foreach ([301 => 'assets', 311 => 'assets', 334 => 'media'] as $uid => $field) {
                yield 'file filter ' . $index . ' of ' . $uid => self::element($uid, '<f:for each="{files}" as="f" key="k">{k} {f.name};</f:for>', $field, ['dataProcessing.10 = BK2K\\BootstrapPackage\\DataProcessing\\FileFilterProcessor', 'dataProcessing.10.' . $setting]);
            }
        }
        foreach (['x = 1', 'as = own', 'fieldName = header', 'fieldName = missing', 'fieldName = bodytext', 'as = data'] as $index => $setting) {
            yield 'flex form ' . $index => self::element(200, '{data.pi_flexform' . self::JSON . '|{own' . self::JSON . '|{data.header' . self::JSON . '|{data.bodytext' . self::JSON . '|{data.settings.title}', 'assets', ['dataProcessing.10 = BK2K\\BootstrapPackage\\DataProcessing\\FlexFormProcessor', 'dataProcessing.10.' . $setting]);
        }
        $files = '<f:for each="{staticFiles}" as="f" key="k">{k} {f.identifier} {f.publicUrl};</f:for>{own.a.name}';
        foreach ([
            ['files.a = fileadmin/images/team.jpg', 'files.b = EXT:bootstrap_package/Resources/Public/Images/Icons/none.svg', 'files.c = 1:/images/logo.png', 'files.d = fileadmin/missing.jpg', 'files.e =', 'files.f.field = title'],
            ['files.a = fileadmin/images/', 'files.b = /etc/passwd', 'files.c = ../../../../../../etc/passwd', 'files.d = EXT:bootstrap_package/../../../../etc/passwd', 'files.e = https://example.com/a.png', 'files.f = EXT:missing/a.png', 'files.g = typo3conf/sites/oracle/config.yaml', 'files.h = //etc/passwd', 'files.i = fileadmin/images/../documents/notes.txt'],
            ['files.a = fileadmin/images/team.jpg', 'as = own'], ['files.a = fileadmin/images/team.jpg', 'if.isTrue = 0'], ['files.4 = fileadmin/images/team.jpg'], ['files.a = fileadmin/documents/semi "quoted" & more.csv'],
        ] as $index => $settings) {
            yield 'static files ' . $index => self::page('[' . $files . ']', ['dataProcessing.10 = BK2K\\BootstrapPackage\\DataProcessing\\StaticFilesProcessor', ...array_map(static fn(string $line): string => 'dataProcessing.10.' . $line, $settings)]);
        }
        yield 'container without a parent' => self::processor('ContainerContextProcessor', [], 'containerContext');
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(string $scenario): void
    {
        [$typoScript, $query, $constants] = json_decode($scenario, true, 512, JSON_THROW_ON_ERROR) + [2 => []];
        $isConstant = static fn(string $line): bool => str_starts_with($line, 'CONSTANTS ');
        foreach (array_filter($typoScript, $isConstant) as $line) {
            $constants[] = substr($line, strlen('CONSTANTS '));
        }
        $typoScript = array_filter($typoScript, static fn(string $line): bool => !$isConstant($line));
        foreach (['content', 'flexform'] as $set) {
            $this->importCSVDataSet(__DIR__ . '/../../frontend/oracle/ContentFixtures/' . $set . '.csv');
        }
        $this->provideFiles();
        foreach (['files', 'collections', 'relations'] as $set) {
            $this->importCSVDataSet(__DIR__ . '/../../frontend/oracle/ContentFixtures/' . $set . '.csv');
        }
        $this->importCSVDataSet(__DIR__ . '/Fixtures/references.csv');
        $this->createWrappers(self::PROCESSOR_PATH);
        $this->writeSiteConfiguration('oracle', $this->buildSiteConfiguration(1, 'https://website.local/'), [$this->buildDefaultLanguageConfiguration('EN', '/')], [], ['rust-oracle/content']);
        $site = $this->instancePath . '/typo3conf/sites/oracle/';
        file_put_contents($site . 'settings.yaml', "own:\n  a: 1\n  flag: true\n  off: false\nplugin:\n  bootstrap_package:\n    settings:\n      scss:\n        disable: false\n");
        file_put_contents($site . 'constants.typoscript', implode("\n", ['page.a = <1>', 'page.nested.b = 2', 'page.nested.c = three', 'page.nested.c.d = 4', 'pages.x = other', 'other.a = b', ...$constants]));
        file_put_contents($site . 'setup.typoscript', implode("\n", ['config.disableAllHeaderCode = 1', 'config.contentObjectExceptionHandler = 0', 'page >', 'page = PAGE', ...$typoScript]));

        $this->get(CacheManager::class)->flushCaches();
        $stylesheets = $this->instancePath . '/typo3temp/assets/bootstrappackage/css';
        GeneralUtility::rmdir($stylesheets, true);
        $shared = ['database' => $this->databaseContents(), 'files' => $this->fileList()];
        $recorded = [
            'url' => self::BASE . $query,
            'execTime' => $GLOBALS['EXEC_TIME'],
            'simAccessTime' => $GLOBALS['SIM_ACCESS_TIME'],
            'sites' => $this->siteFiles(),
        ];
        try {
            $response = $this->executeFrontendSubRequest(new InternalRequest(self::BASE . $query));
            $recorded['response'] = ['status' => $response->getStatusCode(), 'body' => (string)$response->getBody()];
        } catch (\Throwable $error) {
            $recorded['response'] = ['exception' => $error->getCode(), 'message' => $error->getMessage(), 'class' => $error::class, 'body' => ''];
        }
        foreach (glob($stylesheets . '/*.css') as $file) {
            $recorded['css'][substr(basename($file), 0, -69)] = file_get_contents($file);
        }
        $recorded['executions'] = $this->executions(self::PROCESSOR_PATH);
        self::$scenarios[$this->dataName()] = $recorded;
        self::$environment = $this->environment() + ['shared' => $shared];
        self::assertNotSame(404, $recorded['response']['status'] ?? 0);
    }
}
