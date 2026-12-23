<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Resource;

use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Imaging\Exception\InvalidSvgException;
use TYPO3\CMS\Core\Imaging\ImageDimension;
use TYPO3\CMS\Core\Imaging\ImageManipulation\Area;
use TYPO3\CMS\Core\Imaging\Svg\SvgDocumentFactory;
use TYPO3\CMS\Core\Imaging\Svg\SvgDocumentService;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records what `SvgDocumentService::cropScale()` and `toXml()` make of SVG documents: files of
 * the repository and markup that shows how the DOM is copied and serialized.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/resource/oracle/SvgCropOracleTest.php
 */
final class SvgCropOracleTest extends FunctionalTestCase
{
    private const FILES = [
        'typo3/sysext/frontend/Tests/Functional/Fixtures/ViewHelperImages/ImageViewHelperTest1.svg',
        'typo3/sysext/frontend/Tests/Functional/Fixtures/ViewHelperImages/ImageViewHelperTest2.svg',
        'typo3/sysext/core/Resources/Public/Images/typo3_orange.svg',
        'typo3/sysext/theme_camino/Resources/Public/Images/BackendLayouts/CaminoStartpage.svg',
        'typo3/sysext/backend/Resources/Public/Icons/Extension.svg',
    ];

    private const DOCUMENTS = [
        'empty' => '<svg/>',
        'empty with closing tag' => '<svg xmlns="http://www.w3.org/2000/svg"></svg>',
        'without namespace' => '<svg width="10" height="20"><g><rect/><rect></rect></g></svg>',
        'formatted' => '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 40"><g><g><rect/></g><path d="M0"/></g><!-- comment --><?target data?><?target?><![CDATA[a < b]]></svg>',
        'mixed content' => '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0,0,30,40"><g><rect/><rect/></g><text>Some <tspan><a><b/></a></tspan> text</text></svg>',
        'white space' => "<svg xmlns='http://www.w3.org/2000/svg' width='100mm' height='50%'>\r\n\t<g>\r\n<rect/><rect/>\r</g>\n</svg>",
        'white space only' => '<svg xmlns="http://www.w3.org/2000/svg"> </svg>',
        'attributes' => "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"\" class='a\"b &lt;&gt;&amp;&apos;&quot; >' title=\"a\tb\nc&#9;&#10;&#13;d\" height=\"5\"><path/></svg>",
        'text' => '<svg xmlns="http://www.w3.org/2000/svg">&lt;&gt;&amp;&quot;&apos; "\' &#13;&#10;&#9;&#160;<path/></svg>',
        'unicode' => '<svg xmlns="http://www.w3.org/2000/svg" title="Ä€😀"><title>Ä€😀&#228;</title><!-- ä --></svg>',
        'declared encoding' => '<?xml version="1.0" encoding="utf-8" standalone="no"?><svg xmlns="http://www.w3.org/2000/svg" title="Ä"><title>Ä</title></svg>',
        'doctype' => '<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd"><!-- before --><svg xmlns="http://www.w3.org/2000/svg"><path/></svg><!-- after -->',
        'namespaces' => '<svg version="1.1" xmlns:xlink="http://www.w3.org/1999/xlink" id="x" xmlns="http://www.w3.org/2000/svg" xlink:href="#a" xmlns:i="urn:i"><use xlink:href="#b" i:a="1"/><i:switch><g xmlns="http://www.w3.org/2000/svg"/><x xmlns="urn:x" xmlns:xlink="http://www.w3.org/1999/xlink" xlink:href="#c"/></i:switch></svg>',
        'prefixes of the root' => '<svg xmlns="http://www.w3.org/2000/svg" xmlns:i="urn:i" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:u="urn:u" i:version="1"><i:view i:a="1"><path/></i:view><use xlink:href="#b"/></svg>',
        'prefix without default namespace' => '<svg xmlns:xlink="http://www.w3.org/1999/xlink"><use xlink:href="#b"/></svg>',
        'nested namespace' => '<svg><g xmlns="http://www.w3.org/2000/svg"><path/></g></svg>',
        'nested prefix' => '<svg xmlns="http://www.w3.org/2000/svg"><use xmlns:xlink="http://www.w3.org/1999/xlink" xlink:href="#b"/></svg>',
        'prefixed root' => '<s:svg xmlns:s="http://www.w3.org/2000/svg" width="5" height="6"><s:g/></s:svg>',
        'svg as second namespace' => '<svg xmlns:s="http://www.w3.org/2000/svg" xmlns="http://www.w3.org/2000/svg"><s:g/><g/></svg>',
        'undeclared prefix' => '<svg xmlns="http://www.w3.org/2000/svg"><use xlink:href="#b"/><x:y/></svg>',
        'other namespace' => '<svg xmlns="urn:other"><g/></svg>',
        'xml attributes' => '<svg xmlns="http://www.w3.org/2000/svg" xml:space="preserve" xml:lang="de"><g xml:id="g"/></svg>',
        'aspect ratio' => '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 40" preserveAspectRatio="xMinYMin &amp; slice" width="60"/>',
        'entity' => '<!DOCTYPE svg [<!ENTITY ns "http://www.w3.org/2000/svg"><!ENTITY e "x">]><svg xmlns="http://www.w3.org/2000/svg" a="&e;"><g>&e;</g></svg>',
        'broken' => '<svg><g></svg>',
        'no xml' => 'text',
        'nothing' => ' ',
    ];

    private const CROPS = [
        [[0.0, 0.0, 100.0, 50.0], [200, 100]],
        [[10.9, -5.5, 33.5, 2.49], [64, 65]],
    ];

    #[Test]
    public function record(): void
    {
        $documents = [];
        foreach (self::FILES as $file) {
            $documents[$file] = file_get_contents(ORIGINAL_ROOT . $file);
        }
        $recorded = [];
        foreach ($documents + self::DOCUMENTS as $name => $svg) {
            foreach (self::CROPS as [$area, $dimension]) {
                $case = ['name' => $name, 'svg' => isset($documents[$name]) ? null : $svg, 'area' => $area, 'dimension' => $dimension];
                try {
                    $service = $this->get(SvgDocumentService::class);
                    $document = $service->cropScale($this->get(SvgDocumentFactory::class)->fromString($svg), new Area(...$area), new ImageDimension(...$dimension));
                    $case['xml'] = $service->toXml($document);
                } catch (InvalidSvgException $exception) {
                    $case['exception'] = $exception->getCode();
                }
                $recorded[] = $case;
            }
        }
        file_put_contents(
            __DIR__ . '/../tests/fixtures/imaging/svg-crop.json',
            json_encode($recorded, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION) . "\n"
        );
        self::assertCount(64, $recorded);
    }
}
