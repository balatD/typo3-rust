<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use Psr\Http\Message\ResponseInterface;
use Psr\Http\Message\ServerRequestInterface;
use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\Frontend\Http\Application;

require_once __DIR__ . '/FrontendLoginOracleTest.php';

/**
 * Records the headers of debug mode: parse time, cache tags and lifetime, and pages of the cache.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/DebugOracleTest.php
 */
final class DebugOracleTest extends FrontendLoginOracleTest
{
    protected const FIXTURE = 'debug.json';

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]]],
    ];

    public static function scenarios(): \Generator
    {
        $steps = [
            self::get_('/'),
            self::get_('/', ['time' => 5]),
            self::get_('/public', ['time' => 6]),
            self::get_('/timeout', ['time' => 7]),
            self::get_('/timeout', ['time' => 9]),
            self::get_('/shortcut', ['time' => 10]),
            self::get_('/nowhere', ['time' => 11]),
            self::get_('/members', ['time' => 12]),
            self::get_('/', ['time' => 13, 'backendUser' => 1]),
        ];
        $debug = ['FE' => ['debug' => true]];
        yield 'FE.debug' => [$steps, $debug];
        yield 'config.debug' => [$steps, [], ['config.debug = 1']];
        yield 'config.debug off' => [$steps, $debug, ['config.debug = 0']];
        yield 'both' => [$steps, $debug, ['config.debug = 1']];
        yield 'no cache' => [$steps, $debug, ['config.no_cache = 1']];
        yield 'formats of dates' => [$steps, $debug + ['SYS' => ['ddmmyy' => 'd.m.Y', 'hhmm' => 'H-i']]];
        yield 'lifetime of the cache' => [$steps, $debug, ['config.cache_period = 100', 'config.sendCacheHeaders = 1']];
        yield 'many tags' => [[self::get_('/'), self::get_('/', ['time' => 1])], $debug, [], ["UPDATE pages SET cache_tags = '" . implode(',', array_map(static fn(int $i): string => 'a_tag_with_a_long_name_' . $i, range(1, 700))) . "' WHERE uid = 1"]];
        yield 'error page' => [
            [self::get_('/nowhere'), self::get_('/members')], [], ['config.debug = 1'], [],
            ['oracle' => [['rootPageId' => 1, 'base' => 'http://website.local/'], [['languageId' => 0, 'title' => 'English', 'navigationTitle' => '', 'base' => '/', 'locale' => 'en_US.UTF8', 'flag' => 'global']], [['errorCode' => 404, 'errorHandler' => 'Page', 'errorContentSource' => 't3://page?uid=2']]]],
        ];
        yield 'error page with FE.debug' => [
            [self::get_('/nowhere'), self::get_('/members')], $debug, [], [],
            ['oracle' => [['rootPageId' => 1, 'base' => 'http://website.local/'], [['languageId' => 0, 'title' => 'English', 'navigationTitle' => '', 'base' => '/', 'locale' => 'en_US.UTF8', 'flag' => 'global']], [['errorCode' => 404, 'errorHandler' => 'Page', 'errorContentSource' => 't3://page?uid=2']]]],
        ];
    }

    /**
     * Only whether a time was taken is recorded.
     */
    protected function handle(Application $application, ServerRequestInterface $request): ResponseInterface
    {
        $response = parent::handle($application, $request);
        $time = $response->getHeaderLine('X-TYPO3-Parsetime');
        return in_array($time, ['', '0ms'], true) ? $response : $response->withHeader('X-TYPO3-Parsetime', 'time');
    }
}
