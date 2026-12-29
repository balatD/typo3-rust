<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Html;

use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Core\SystemEnvironmentBuilder;
use TYPO3\CMS\Core\Html\SanitizerBuilderFactory;
use TYPO3\CMS\Core\Http\NormalizedParams;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records what the default HTML sanitizer makes of the SVG documents that `SvgSanitizerOracleTest.php` recorded, in
 * the middle of HTML.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/html/oracle/SvgInHtmlOracleTest.php
 */
final class SvgInHtmlOracleTest extends FunctionalTestCase
{
    #[Test]
    public function record(): void
    {
        $request = new ServerRequest('http://localhost/', 'GET', 'php://input', [], ['HTTP_HOST' => 'localhost', 'SCRIPT_NAME' => '/index.php', 'REQUEST_URI' => '/', 'SCRIPT_FILENAME' => '/index.php']);
        $request = $request->withAttribute('applicationType', SystemEnvironmentBuilder::REQUESTTYPE_FE);
        $GLOBALS['TYPO3_REQUEST'] = $request->withAttribute('normalizedParams', NormalizedParams::createFromRequest($request));
        // libxml reports the prefixes without a namespace
        set_error_handler(static fn(): bool => true);
        $sanitizer = (new SanitizerBuilderFactory())->build('default')->build();
        $documents = json_decode((string)file_get_contents(__DIR__ . '/../../svg/tests/fixtures/sanitized.json'), true);
        $lines = [];
        foreach ($documents as $index => [$name, $svg]) {
            $isContent = str_starts_with($name, 'content: ') || str_starts_with($name, 'string in');
            if (!$isContent && !((str_starts_with($name, 'changed') || str_starts_with($name, 'random')) && $index % 5 === 0)) {
                continue;
            }
            // Without the prefix of XLink for something else and references in namespaces, where the HTML parser itself
            // is different in Rust
            if (preg_match('/xmlns[^=]*=\s*["\'][^"\']*&/', $svg) || preg_match_all('#xmlns:xlink=.(?!http://www.w3.org/1999/xlink["\'])#i', $svg)) {
                continue;
            }
            $html = '<p>a ' . $svg . ' b</p>';
            $lines[] = json_encode([$html, $sanitizer->sanitize($html)], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_LINE_TERMINATORS | JSON_THROW_ON_ERROR);
        }
        file_put_contents(__DIR__ . '/../tests/fixtures/svg.json', "[\n" . implode(",\n", $lines) . "\n]\n");
        restore_error_handler();
        self::assertGreaterThan(1000, count($lines));
    }
}
