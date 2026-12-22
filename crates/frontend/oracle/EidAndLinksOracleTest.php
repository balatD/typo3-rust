<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Crypto\HashAlgo;
use TYPO3\CMS\Core\Crypto\HashService;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Resource\ProcessedFile;
use TYPO3\CMS\Core\Resource\ResourceFactory;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Frontend\Page\CacheHashCalculator;
use TYPO3\TestingFramework\Core\Functional\Framework\Frontend\InternalRequest;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records the eID scripts `tx_cms_showpic` and `dumpFile` with valid, rejected and tampered
 * requests on a public and a non-public storage, and pages with record links (page TSconfig from
 * packages, site sets, the site and the root line), `config.linkVars`, `queryParameters`,
 * `returnLast = result` and file dump URLs.
 *
 * The response, the changed tables and the new files are recorded; ImageMagick runs through
 * wrapper scripts as in ContentRenderingOracleTest.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/EidAndLinksOracleTest.php
 */
final class EidAndLinksOracleTest extends FunctionalTestCase
{
    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF8'],
        'DE' => ['id' => 1, 'title' => 'Deutsch', 'locale' => 'de_DE.UTF8'],
        'FR' => ['id' => 2, 'title' => 'French', 'locale' => 'fr_FR.UTF8'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content'];
    protected array $testExtensionsToLoad = [
        'crates/frontend/oracle/Extensions/rust_oracle_links',
    ];

    private const MTIME = 1733300000;
    private const BINARIES = ['gm', 'convert', 'identify', 'composite'];
    /** The wrappers of the binaries; the configuration of sub requests is read from files. */
    private const PROCESSOR_PATH = '/tmp/typo3-links-oracle-processor/';
    private const BASE = 'https://website.local';

    protected array $configurationToUseInTestInstance = [
        'FE' => [
            'eID_include' => [
                'custom' => 'Vendor\\Custom\\Controller::handle',
            ],
        ],
        'GFX' => [
            'processor' => 'ImageMagick',
            'processor_path' => self::PROCESSOR_PATH,
        ],
    ];

    /** Storage folder and file in the order they are indexed (sys_file uid 1, 2, …). */
    private const FILES = [
        'fileadmin/images/logo.png' => 'typo3/sysext/frontend/Tests/Functional/Fixtures/Images/typo3-logo.png',
        'fileadmin/images/small.jpg' => 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/file.jpg',
        'fileadmin/documents/notes.txt' => ['content' => "Public notes\n"],
        'fileadmin/images/denied.php.jpg' => 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/file.jpg',
        'fileadmin/images/gone.jpg' => 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/file.jpg',
        'private/images/secret.jpg' => 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/file.jpg',
        'private/documents/report.pdf' => 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/file.pdf',
        'private/documents/notes.txt' => ['content' => "Private notes\n"],
        'private/documents/drawing.svg' => ['content' => '<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>'],
        'private/documents/missing.txt' => ['content' => "Missing\n"],
    ];

    private static array $environment = [];
    private static array $scenarios = [];

    /**
     * Query arguments of `tx_cms_showpic` as ContentObjectRenderer::imageLinkWrap() creates them
     * for a file and its parameters (a string is signed as it is); `$changes` tamper with them
     * afterwards.
     */
    private static function showPicture(string $file, array|string $parameters, array $changes = []): array
    {
        return ['type' => 'showpic', 'file' => $file, 'parameters' => $parameters, 'changes' => $changes];
    }

    /**
     * Query arguments of `dumpFile`: `$parameters` are signed, `$changes` applied afterwards.
     */
    private static function dumpFile(array $parameters, array $changes = []): array
    {
        return ['type' => 'dump', 'parameters' => $parameters, 'changes' => $changes];
    }

    public static function eidScenarios(): \Generator
    {
        $zoom = ['width' => '40m', 'height' => '30', 'bodyTag' => '<body style="margin:0; background:#fff;">', 'title' => 'Zoom <1>'];
        yield 'picture' => [self::showPicture('1', $zoom)];
        yield 'picture without parameters' => [self::showPicture('2', [])];
        yield 'picture by identifier' => [self::showPicture('1:/images/small.jpg', ['width' => '40'])];
        yield 'picture cropped' => [self::showPicture('2', ['width' => '30', 'crop' => '{"x":10,"y":5,"width":60,"height":40}'])];
        yield 'picture with markers' => [self::showPicture('2', ['title' => '###IMAGE### "quoted" ###BODY###', 'width' => '20c', 'height' => '20c'])];
        yield 'picture with integer parameters' => [self::showPicture('2', ['width' => 25, 'height' => 25])];
        yield 'picture with negative size' => [self::showPicture('2', ['width' => '-5', 'height' => 'abc'])];
        yield 'picture with unknown parameters' => [self::showPicture('2', ['width' => '30', 'content' => 'injected', 'frame' => 1, 'file' => 1])];
        yield 'picture with frame argument' => [self::showPicture('2', ['width' => '30'], ['frame' => '1'])];
        yield 'picture with signed text' => [self::showPicture('2', 'no json')];
        yield 'picture with empty title and body tag' => [self::showPicture('2', ['title' => '', 'bodyTag' => ''])];
        yield 'picture with null title' => [self::showPicture('2', ['title' => null, 'width' => '30'])];
        yield 'picture of the private storage' => [self::showPicture('6', $zoom)];
        yield 'picture of a text file' => [self::showPicture('3', $zoom)];
        yield 'picture of a pdf file' => [self::showPicture('7', [])];
        yield 'picture denied by name' => [self::showPicture('4', $zoom)];
        yield 'picture of a removed file' => [self::showPicture('5', $zoom)];
        yield 'picture unknown' => [self::showPicture('999', $zoom)];
        yield 'picture with negative uid' => [self::showPicture('-1', $zoom)];
        yield 'picture zero' => [self::showPicture('0', $zoom)];
        yield 'picture of a folder' => [self::showPicture('1:/images/', $zoom)];
        yield 'picture unknown by identifier' => [self::showPicture('1:/images/unknown.jpg', $zoom)];
        yield 'picture outside of the storage' => [self::showPicture('1:/../typo3conf/system/settings.php', $zoom)];
        yield 'picture of the fallback storage' => [self::showPicture('fileadmin/images/small.jpg', ['width' => '30'])];
        yield 'picture tampered file' => [self::showPicture('1', $zoom, ['file' => '6'])];
        yield 'picture tampered file as list' => [self::showPicture('1', $zoom, ['file' => ['1']])];
        yield 'picture tampered parameters' => [self::showPicture('1', $zoom, ['parameters' => [base64_encode('{"width":"4000"}')]])];
        yield 'picture additional parameter chunk' => [self::showPicture('1', $zoom, ['parameters' => [9 => 'AAAA']])];
        yield 'picture parameters in other chunks' => [self::showPicture('2', ['width' => '30'], ['parameters' => 'chunks'])];
        yield 'picture parameters as string' => [self::showPicture('1', $zoom, ['parameters' => 'e30='])];
        yield 'picture parameters nested' => [self::showPicture('1', $zoom, ['parameters' => [['e30=']]])];
        yield 'picture without parameters argument' => [self::showPicture('1', $zoom, ['parameters' => null])];
        yield 'picture without file' => [self::showPicture('1', $zoom, ['file' => null])];
        yield 'picture without hash' => [self::showPicture('1', $zoom, ['md5' => null])];
        yield 'picture empty hash' => [self::showPicture('1', $zoom, ['md5' => ''])];
        yield 'picture hash as list' => [self::showPicture('1', $zoom, ['md5' => ['x']])];
        yield 'picture wrong hash' => [self::showPicture('1', $zoom, ['md5' => str_repeat('0', 64)])];
        yield 'picture hash in upper case' => [self::showPicture('1', $zoom, ['md5' => 'upper'])];
        yield 'picture hash shortened' => [self::showPicture('1', $zoom, ['md5' => 'short'])];
        yield 'picture with the secret of dumpFile' => [['secret' => 'resourceStorageDumpFile'] + self::showPicture('1', $zoom)];

        yield 'dump private file' => [self::dumpFile(['t' => 'f', 'f' => 8])];
        yield 'dump public file' => [self::dumpFile(['t' => 'f', 'f' => 3])];
        yield 'dump image' => [self::dumpFile(['t' => 'f', 'f' => 6])];
        yield 'dump pdf' => [self::dumpFile(['t' => 'f', 'f' => 7])];
        yield 'dump svg' => [self::dumpFile(['t' => 'f', 'f' => 9])];
        yield 'dump download' => [self::dumpFile(['t' => 'f', 'f' => 8, 'dl' => 1, 'fn' => 'renamed.txt'])];
        yield 'dump alternative name' => [self::dumpFile(['t' => 'f', 'f' => 8, 'fn' => 'My notes.txt'])];
        yield 'dump resized' => [self::dumpFile(['t' => 'f', 'f' => 6, 's' => '40:30c:0:0:0:0'])];
        yield 'dump with maximum' => [self::dumpFile(['t' => 'f', 'f' => 6, 's' => '::0:0:50:20'])];
        yield 'dump with minimum' => [self::dumpFile(['t' => 'f', 'f' => 6, 's' => '10::30:0:0:0'])];
        yield 'dump crop variant of a file' => [self::dumpFile(['t' => 'f', 'f' => 6, 'cv' => 'default'])];
        yield 'dump reference' => [self::dumpFile(['t' => 'r', 'r' => 2])];
        yield 'dump reference cropped' => [self::dumpFile(['t' => 'r', 'r' => 2, 'cv' => 'default'])];
        yield 'dump reference cropped and resized' => [self::dumpFile(['t' => 'r', 'r' => 2, 's' => '30::0:0:0:0', 'cv' => 'default'])];
        yield 'dump reference with unknown crop variant' => [self::dumpFile(['t' => 'r', 'r' => 2, 'cv' => 'unknown'])];
        yield 'dump reference of a public file' => [self::dumpFile(['t' => 'r', 'r' => 1, 'dl' => 1])];
        yield 'dump processed file' => [self::dumpFile(['t' => 'p', 'p' => 1])];
        yield 'dump processed file resized again' => [self::dumpFile(['t' => 'p', 'p' => 1, 's' => '10:10:0:0:0:0'])];
        yield 'dump hidden reference' => [self::dumpFile(['t' => 'r', 'r' => 4])];
        yield 'dump deleted reference' => [self::dumpFile(['t' => 'r', 'r' => 5])];
        yield 'dump reference to a missing file' => [self::dumpFile(['t' => 'r', 'r' => 6])];
        yield 'dump reference to a denied file' => [self::dumpFile(['t' => 'r', 'r' => 7])];
        yield 'dump denied by name' => [self::dumpFile(['t' => 'f', 'f' => 4])];
        yield 'dump removed file' => [self::dumpFile(['t' => 'f', 'f' => 5])];
        yield 'dump missing file' => [self::dumpFile(['t' => 'f', 'f' => 10])];
        yield 'dump unknown file' => [self::dumpFile(['t' => 'f', 'f' => 999])];
        yield 'dump negative uid' => [self::dumpFile(['t' => 'f', 'f' => -1])];
        yield 'dump unknown reference' => [self::dumpFile(['t' => 'r', 'r' => 999])];
        yield 'dump unknown processed file' => [self::dumpFile(['t' => 'p', 'p' => 999])];
        yield 'dump signed without selector' => [self::dumpFile(['t' => 'f'])];
        yield 'dump signed without type' => [self::dumpFile(['f' => 8])];
        yield 'dump signed with other type' => [self::dumpFile(['t' => 'r', 'f' => 8])];
        yield 'dump signed with two selectors' => [self::dumpFile(['t' => 'f', 'f' => 8, 'r' => 2])];
        yield 'dump without token' => [self::dumpFile(['t' => 'f', 'f' => 8], ['token' => null])];
        yield 'dump empty token' => [self::dumpFile(['t' => 'f', 'f' => 8], ['token' => ''])];
        yield 'dump token as list' => [self::dumpFile(['t' => 'f', 'f' => 8], ['token' => ['x']])];
        yield 'dump wrong token' => [self::dumpFile(['t' => 'f', 'f' => 8], ['token' => str_repeat('0', 64)])];
        yield 'dump token in upper case' => [self::dumpFile(['t' => 'f', 'f' => 8], ['token' => 'upper'])];
        yield 'dump token shortened' => [self::dumpFile(['t' => 'f', 'f' => 8], ['token' => 'short'])];
        yield 'dump tampered uid' => [self::dumpFile(['t' => 'f', 'f' => 8], ['f' => '7'])];
        yield 'dump uid cast to the signed one' => [self::dumpFile(['t' => 'f', 'f' => 8], ['f' => '8abc'])];
        yield 'dump uid as list' => [self::dumpFile(['t' => 'f', 'f' => 8], ['f' => ['8']])];
        yield 'dump selector moved' => [self::dumpFile(['t' => 'f', 'f' => 8], ['f' => null, 'r' => '8'])];
        yield 'dump type and selector moved' => [self::dumpFile(['t' => 'f', 'f' => 2], ['t' => 'r', 'f' => null, 'r' => '2'])];
        yield 'dump additional size' => [self::dumpFile(['t' => 'f', 'f' => 6], ['s' => '4000:4000:0:0:0:0'])];
        yield 'dump additional download' => [self::dumpFile(['t' => 'f', 'f' => 8], ['dl' => '1'])];
        yield 'dump download zero' => [self::dumpFile(['t' => 'f', 'f' => 8], ['dl' => '0'])];
        yield 'dump additional name' => [self::dumpFile(['t' => 'f', 'f' => 8], ['fn' => 'evil.html'])];
        yield 'dump parameters moved between names' => [self::dumpFile(['t' => 'f', 'f' => 8, 's' => 'x.txt'], ['s' => null, 'fn' => 'x.txt'])];
        yield 'dump unrelated argument' => [self::dumpFile(['t' => 'f', 'f' => 8], ['utm' => 'x'])];
        yield 'dump with the secret of the picture' => [['secret' => 'tx_cms_showpic'] + self::dumpFile(['t' => 'f', 'f' => 8])];
        yield 'dump in the german language' => [self::dumpFile(['t' => 'f', 'f' => 8]), '/de/'];

        yield 'eID unknown' => [['type' => 'query', 'query' => ['eID' => 'unknown']]];
        yield 'eID empty' => [['type' => 'query', 'query' => ['eID' => '']]];
        yield 'eID as list' => [['type' => 'query', 'query' => ['eID' => ['dumpFile']]]];
        yield 'eID of the picture without arguments' => [['type' => 'query', 'query' => ['eID' => 'tx_cms_showpic']]];
        yield 'eID of the dump without arguments' => [['type' => 'query', 'query' => ['eID' => 'dumpFile']]];
        yield 'eID in the body' => [['type' => 'query', 'query' => ['eID' => 'dumpFile'], 'body' => ['eID' => 'unknown']]];
        yield 'eID on an unknown page' => [self::dumpFile(['t' => 'f', 'f' => 8]), '/does-not-exist'];
    }

    public static function linkScenarios(): \Generator
    {
        $record = 't3://record?identifier=';
        $records = [];
        foreach (['category', 'forced', 'group', 'imported', 'included', 'constant', 'otherSite', 'elseSite', 'onlyNews', 'siteFile', 'pageField', 'newsField', 'external', 'parts', 'options', 'unknownTable', 'onlyTypoScript', 'noTypoScript', 'undefined'] as $identifier) {
            $records[$identifier] = 'parameter = ' . $record . $identifier . '&uid=1';
        }
        foreach ([2, 3, 4, 5, 6, 7, 999] as $uid) {
            $records['uid ' . $uid] = 'parameter = ' . $record . 'category&uid=' . $uid;
            $records['forced uid ' . $uid] = 'parameter = ' . $record . 'forced&uid=' . $uid;
        }
        $records += [
            'fragment' => 'parameter = ' . $record . 'category&uid=1#part',
            'numeric fragment' => 'parameter = ' . $record . 'options&uid=1#12',
            'own parts' => 'parameter = ' . $record . 'category&uid=1 _blank own-class "Own title" &own=1 noopener',
            'own parts over configured ones' => 'parameter = ' . $record . 'parts&uid=1 - own-class - &own=1',
            'parameters' => 'parameter = ' . $record . 'category&uid=1&foo=bar&nested[a]=1&nested[b]=2',
            'parameters over configured ones' => 'parameter = ' . $record . 'category&uid=1&category=9',
            'parameters with queryParameters' => 'parameter = ' . $record . 'options&uid=1&foo=bar',
            'language argument' => 'parameter = ' . $record . 'category&uid=1&_language=1',
            'L argument' => 'parameter = ' . $record . 'category&uid=2&L=1',
            'argument of a strict language' => 'parameter = ' . $record . 'category&uid=1&L=2',
            'argument of a strict language untranslated' => 'parameter = ' . $record . 'category&uid=2&L=2',
            'forced argument of a strict language untranslated' => 'parameter = ' . $record . 'forced&uid=2&L=2',
            'unknown language argument' => 'parameter = ' . $record . 'category&uid=1&L=7',
            'language option' => "parameter = {$record}category&uid=1\nlanguage = 1",
            'language option and argument' => "parameter = {$record}category&uid=2&L=1\nlanguage = 0",
            'additional parameters' => "parameter = {$record}category&uid=1\nadditionalParams = &more=1",
            'other options' => "parameter = {$record}category&uid=1\ntarget = _parent\nATagParams = data-x=\"1\"\ntitle = Title\nforceAbsoluteUrl = 1",
            'parameter with stdWrap' => "parameter = {$record}category&uid=\nparameter.append = TEXT\nparameter.append.value = 1",
            'url only' => "parameter = {$record}category&uid=1\nreturnLast = url",
            'as result' => "parameter = {$record}parts&uid=1\nreturnLast = result",
            'wrapped' => "parameter = {$record}category&uid=1\nwrap = <b>|</b>",
            'without uid' => 'parameter = ' . $record . 'category&uid=abc',
            'page of type link to a record' => 'parameter = 6',
        ];
        yield 'record links' => ['/news', self::links($records)];
        yield 'record links without text' => ['/news', self::links(array_slice($records, 0, 3), '')];
        yield 'record links german' => ['/de/neuigkeiten', self::links($records)];
        yield 'record links french strict' => ['/fr/nouvelles', self::links($records)];
        yield 'record links on the root page' => ['/', self::links($records)];

        $results = [
            'page' => 'parameter = 2',
            'page parts' => 'parameter = 2 _blank my-class "A ""title"" ä/b" &x=1',
            'attributes' => "parameter = https://typo3.org/ _blank\nATagParams = data-a=\"1\" class=\"x\" rel=\"me\"",
            'popup' => 'parameter = https://typo3.org/ 200x300:resizable=1',
            'email' => 'parameter = info@example.com',
            'wrap is ignored' => "parameter = 2\nwrap = <b>|</b>",
            'not linked' => 'parameter = 999',
        ];
        $results = array_map(static fn(string $link): string => $link . "\nreturnLast = result", $results);
        yield 'links as result' => ['/news', self::links($results, 'Text & <b>more</b>')];
        yield 'links as result without text' => ['/news', self::links($results, '')];

        $linkVars = [
            'page' => 'parameter = 2',
            'current page' => 'parameter = 3',
            'current page with fragment' => "parameter = 3\nsection = part",
            'own value' => "parameter = 2\nadditionalParams = &foo=7&own=1",
            'type' => 'parameter = 2,98',
            'record' => 'parameter = ' . $record . 'category&uid=1',
            'query string' => "parameter = 2\naddQueryString = 1",
            'untrusted query string' => "parameter = 2\naddQueryString = untrusted",
            'untrusted query string without some' => "parameter = 2\naddQueryString = untrusted\naddQueryString.exclude = foo,list[a],arr",
            'external' => 'parameter = https://typo3.org/',
            'queryParameters as text' => "parameter = 2\nqueryParameters = text",
        ];
        $setting = 'config.linkVars = foo(int), bar(a|b|c), range(10-20), baz, qux(/^[a-z,]+$/i), arr|key(1-5), arr|deep|er, word(hello), list(array), single(int), text|1, broken(/[/), open(x'
            . "\npage.5 = TEXT\npage.5.data = TSFE:linkVars\npage.5.htmlSpecialChars = 1\npage.5.wrap = <li>|</li>";
        $content = self::links($linkVars) . "\n" . $setting;
        $good = 'foo=1&bar=b&range=15&baz=x%20y%26z&qux=ABC&arr[key]=3&arr[deep][er]=q&word=hello&list[a]=1&list[b][c]=2&text=xyz&other=1';
        $bad = 'foo=1a&bar=d&range=21&qux=a1&arr[key]=6&arr[deep]=no&word=Hello&list=1&single[0]=1&broken=x&open=x';
        yield 'link variables allowed' => ['/news?' . $good, $content];
        yield 'link variables rejected' => ['/news?' . $bad, $content];
        yield 'link variables of the edge of a range' => ['/news?foo=-3&range=10&bar=a%7Cb&word=', $content];
        yield 'link variables missing' => ['/news', $content];
        yield 'link variables with the language' => ['/news?L=1&foo=2', self::links($linkVars) . "\nconfig.linkVars = L(0-1),foo"];
        yield 'link variables zero' => ['/news?foo=1', self::links($linkVars) . "\nconfig.linkVars = 0"];
        yield 'link variables in a shortcut redirect' => ['/shortcut?foo=5&bar=z&other=1', $setting];

        $template = "page.20 = FLUIDTEMPLATE\npage.20.file = EXT:rust_oracle_links/Resources/Private/Templates/Links.fluid.html"
            . "\npage.20.dataProcessing.10 = files\npage.20.dataProcessing.10.references = 1,2,3\npage.20.dataProcessing.10.as = files\nconfig.linkVars = foo";
        yield 'links of ViewHelpers' => ['/news?foo=5&other=2', $template];
        yield 'links of ViewHelpers german' => ['/de/neuigkeiten', $template];
        yield 'links to private files' => ['/news', self::links([
            'file' => 'parameter = t3://file?uid=8',
            'image' => 'parameter = t3://file?uid=6',
            'public file' => 'parameter = t3://file?uid=3',
            'absolute' => "parameter = t3://file?uid=8\nforceAbsoluteUrl = 1",
        ]) . "\npage.30 = IMAGE\npage.30.file = 6\npage.30.file.treatIdAsReference = 0\npage.30.file.width = 30"];
    }

    /**
     * TypoScript of a list of links by name.
     */
    private static function links(array $links, string $text = 'Text'): string
    {
        $typoScript = "page.10 = COA\n";
        $index = 0;
        foreach ($links as $name => $link) {
            $index += 10;
            $typoScript .= "page.10.$index = TEXT\npage.10.$index {\nvalue = $text\ntypolink {\n$link\n}\nstdWrap.htmlSpecialChars = 0\nouterWrap = <li data-name=\"$name\">|</li>\n}\n";
        }
        return $typoScript;
    }

    #[DataProvider('eidScenarios')]
    #[Test]
    public function recordEid(array $scenario, string $path = '/'): void
    {
        $this->setUpInstance('');
        $query = $this->query($scenario);
        $this->record(self::BASE . $path . '?' . http_build_query($query, '', '&', PHP_QUERY_RFC3986), $scenario['body'] ?? null);
    }

    #[DataProvider('linkScenarios')]
    #[Test]
    public function recordLinks(string $path, string $typoScript): void
    {
        $this->setUpInstance($typoScript);
        $url = self::BASE . $path;
        if (str_contains($path, '?')) {
            $page = str_starts_with($path, '/shortcut') ? 4 : 3;
            $query = parse_url($url, PHP_URL_QUERY);
            $url .= '&cHash=' . $this->get(CacheHashCalculator::class)->generateForParameters($query . '&id=' . $page);
        }
        $this->record($url);
    }

    private function query(array $scenario): array
    {
        if ($scenario['type'] === 'query') {
            return $scenario['query'];
        }
        $hashService = $this->get(HashService::class);
        if ($scenario['type'] === 'showpic') {
            $encoded = base64_encode(is_array($scenario['parameters']) ? json_encode($scenario['parameters']) : $scenario['parameters']);
            $name = 'md5';
            $hash = $hashService->hmac(implode('|', [$scenario['file'], $encoded]), $scenario['secret'] ?? 'tx_cms_showpic', HashAlgo::SHA3_256);
            $query = ['eID' => 'tx_cms_showpic', 'file' => $scenario['file'], 'md5' => $hash, 'parameters' => str_split($encoded, 64)];
        } else {
            $name = 'token';
            $query = ['eID' => 'dumpFile'] + $scenario['parameters'];
            $hash = $hashService->hmac(implode('|', $query), $scenario['secret'] ?? 'resourceStorageDumpFile', HashAlgo::SHA3_256);
            $query['token'] = $hash;
        }
        foreach ($scenario['changes'] as $argument => $value) {
            $query[$argument] = match (true) {
                $argument === $name && $value === 'upper' => strtoupper($hash),
                $argument === $name && $value === 'short' => substr($hash, 0, -1),
                $value === 'chunks' => str_split(implode('', $query['parameters']), 7),
                is_array($value) && array_key_first($value) === 9 => $query['parameters'] + $value,
                default => $value,
            };
        }
        return array_filter($query, static fn($value): bool => $value !== null);
    }

    private function setUpInstance(string $typoScript): void
    {
        $this->importCSVDataSet(__DIR__ . '/LinkFixtures/records.csv');
        $this->createWrappers(self::PROCESSOR_PATH);
        $this->provideFiles();
        $this->createWrappers(self::PROCESSOR_PATH);
        $this->writeSiteConfiguration(
            'oracle',
            $this->buildSiteConfiguration(1, self::BASE . '/'),
            [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
                $this->buildLanguageConfiguration('FR', '/fr/', [], 'strict'),
            ],
            [],
            ['rust-oracle/links'],
        );
        file_put_contents(
            $this->instancePath . '/typo3conf/sites/oracle/page.tsconfig',
            "TCEMAIN.linkHandler.siteFile.configuration.table = sys_category\n"
        );
        $this->get(ConnectionPool::class)->getConnectionForTable('sys_template')->insert('sys_template', [
            'uid' => 1,
            'pid' => 1,
            'title' => 'Oracle',
            'root' => 0,
            'clear' => 0,
            'config' => $typoScript,
        ]);
    }

    private function record(string $url, ?array $body = null): void
    {
        $before = $this->databaseContents();
        $files = $this->fileList();
        $request = new InternalRequest($url);
        if ($body !== null) {
            $request = $request->withParsedBody($body);
        }
        // Lists instead of strings raise "Array to string conversion"
        set_error_handler(static fn(): bool => true, E_WARNING);
        try {
            $response = $this->executeFrontendSubRequest($request);
            $result = [
                'status' => $response->getStatusCode(),
                'headers' => (object)$response->getHeaders(),
                'body' => base64_encode((string)$response->getBody()),
            ];
        } catch (\Throwable $exception) {
            $result = ['exception' => $exception->getCode(), 'class' => $exception::class];
        } finally {
            restore_error_handler();
        }
        $changes = [];
        $after = $this->databaseContents();
        foreach ($after + $before as $table => $_) {
            if (($after[$table] ?? []) !== ($before[$table] ?? [])) {
                $changes[$table] = $after[$table] ?? [];
            }
        }
        self::$scenarios[$this->dataName()] = [
            'url' => $url,
            'body' => $body,
            'execTime' => $GLOBALS['EXEC_TIME'],
            'simAccessTime' => $GLOBALS['SIM_ACCESS_TIME'],
            'database' => $before,
            'sites' => $this->siteFiles(),
            'files' => $files,
            'executions' => $this->executions(self::PROCESSOR_PATH),
            'response' => $result,
            'changes' => (object)$changes,
            'newFiles' => array_map(md5_file(...), array_diff_key($this->storageFiles(), $files)),
        ];
        self::$environment = $this->environment();
        self::assertTrue(true);
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $json = json_encode(
            ['environment' => self::$environment, 'scenarios' => self::$scenarios],
            JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PARTIAL_OUTPUT_ON_ERROR
        );
        $root = rtrim(ORIGINAL_ROOT, '/');
        $json = str_replace([Environment::getProjectPath(), $root], ['/instance', '/repository'], $json);
        file_put_contents(__DIR__ . '/../tests/fixtures/eid-and-links.json', $json . "\n");
    }

    /**
     * All non-empty tables without restrictions; cache tables are left out.
     */
    private function databaseContents(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $contents = [];
        foreach ($connection->createSchemaManager()->listTableNames() as $table) {
            if (str_starts_with($table, 'cache_')) {
                continue;
            }
            $queryBuilder = $connection->createQueryBuilder();
            $queryBuilder->getRestrictions()->removeAll();
            $rows = $queryBuilder->select('*')->from($table)->executeQuery()->fetchAllAssociative();
            if ($rows !== []) {
                $contents[$table] = $rows;
            }
        }
        return $contents;
    }

    /**
     * The files of both storages with a fixed modification time, their index and a processed file
     * (uid 1) of the private storage.
     */
    private function provideFiles(): void
    {
        $root = rtrim(ORIGINAL_ROOT, '/');
        foreach (['fileadmin', 'private'] as $storage) {
            GeneralUtility::rmdir($this->instancePath . '/' . $storage, true);
        }
        foreach (self::FILES as $target => $source) {
            $target = $this->instancePath . '/' . $target;
            GeneralUtility::mkdir_deep(dirname($target));
            if (is_array($source)) {
                file_put_contents($target, $source['content']);
            } else {
                copy($root . '/' . $source, $target);
            }
            touch($target, self::MTIME);
        }
        foreach (['fileadmin' => 1, 'private' => 2] as $storage => $uid) {
            $this->get(ConnectionPool::class)->getConnectionForTable('sys_file_storage')->insert('sys_file_storage', [
                'uid' => $uid,
                'pid' => 0,
                'name' => $storage,
                'driver' => 'Local',
                'configuration' => '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sDEF"><language index="lDEF">'
                    . '<field index="basePath"><value index="vDEF">' . $storage . '/</value></field>'
                    . '<field index="pathType"><value index="vDEF">relative</value></field>'
                    . '<field index="caseSensitive"><value index="vDEF">1</value></field>'
                    . '</language></sheet></data></T3FlexForms>',
                'is_default' => $uid === 1 ? 1 : 0,
                'is_browsable' => 1,
                'is_public' => $uid === 1 ? 1 : 0,
                'is_writable' => 1,
                'is_online' => 1,
                'auto_extract_metadata' => 0,
            ]);
        }
        $resourceFactory = $this->get(ResourceFactory::class);
        foreach (array_keys(self::FILES) as $target) {
            [$storage, $identifier] = explode('/', $target, 2);
            $resourceFactory->retrieveFileOrFolderObject(($storage === 'private' ? '2:/' : '1:/') . $identifier);
        }
        $metadata = $this->get(ConnectionPool::class)->getConnectionForTable('sys_file_metadata');
        $metadata->update('sys_file_metadata', ['title' => 'The "logo"', 'alternative' => 'TYPO3 & more'], ['file' => 1]);
        $resourceFactory->getFileObject(6)->process(ProcessedFile::CONTEXT_IMAGECROPSCALEMASK, ['width' => 20]);
        $this->get(ConnectionPool::class)->getConnectionForTable('sys_file')->update('sys_file', ['missing' => 1], ['uid' => 10]);
        unlink($this->instancePath . '/fileadmin/images/gone.jpg');
        unlink($this->instancePath . '/private/documents/missing.txt');
        foreach ($this->storageFiles() as $file) {
            touch($file, self::MTIME);
        }
    }

    /**
     * @return array<string, string>
     */
    private function storageFiles(): array
    {
        $files = [];
        foreach (['fileadmin', 'private'] as $storage) {
            $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($this->instancePath . '/' . $storage, \FilesystemIterator::SKIP_DOTS));
            foreach ($iterator as $file) {
                $files[substr($file->getPathname(), strlen($this->instancePath) + 1)] = $file->getPathname();
            }
        }
        ksort($files);
        return $files;
    }

    /**
     * The files of the storages: repository path or base64 content, and the modification time.
     */
    private function fileList(): array
    {
        $files = [];
        foreach ($this->storageFiles() as $target => $file) {
            $source = self::FILES[$target] ?? null;
            $files[$target] = is_string($source)
                ? ['source' => $source, 'mtime' => self::MTIME]
                : ['content' => base64_encode((string)file_get_contents($file)), 'mtime' => self::MTIME];
        }
        return $files;
    }

    /**
     * Wrappers of the binaries that log their arguments, run the real binary and keep its output.
     */
    private function createWrappers(string $path): void
    {
        GeneralUtility::rmdir($path, true);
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
     * The executions of the wrappers with the output files they wrote.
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
        return $executions;
    }

    private function siteFiles(): array
    {
        $files = [];
        $path = $this->instancePath . '/typo3conf/sites/';
        $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($path, \FilesystemIterator::SKIP_DOTS));
        foreach ($iterator as $file) {
            $files[substr($file->getPathname(), strlen($path))] = file_get_contents($file->getPathname());
        }
        ksort($files);
        return $files;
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
        $schema = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME)
            ->executeQuery("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'cache_%' AND name NOT LIKE 'sqlite_%'")
            ->fetchFirstColumn();
        return [
            'projectPath' => Environment::getProjectPath(),
            'publicPath' => Environment::getPublicPath(),
            'context' => (string)Environment::getContext(),
            'packages' => $packages,
            'schema' => $schema,
            'tca' => $GLOBALS['TCA'],
            'confVars' => [
                'FE' => $GLOBALS['TYPO3_CONF_VARS']['FE'],
                'SYS' => $GLOBALS['TYPO3_CONF_VARS']['SYS'],
                'BE' => [
                    'fileDenyPattern' => $GLOBALS['TYPO3_CONF_VARS']['BE']['fileDenyPattern'] ?? null,
                    'fileadminDir' => $GLOBALS['TYPO3_CONF_VARS']['BE']['fileadminDir'],
                ],
                'GFX' => $GLOBALS['TYPO3_CONF_VARS']['GFX'],
            ],
        ];
    }
}
