<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;

require_once __DIR__ . '/FrontendLoginOracleTest.php';
require_once __DIR__ . '/WebRequests.php';

/**
 * Records menus with pages a visitor may not see, with another page for all links, and with links to the default
 * language.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/MenuOptionsOracleTest.php
 */
final class MenuOptionsOracleTest extends FrontendLoginOracleTest
{
    use WebRequests;

    protected const FIXTURE = 'menu-options.json';

    protected array $testExtensionsToLoad = [
        'crates/frontend/oracle/Extensions/rust_oracle_login',
    ];

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]]],
    ];

    private const MENU = [
        'page >', 'page = PAGE', 'page.10 = HMENU', 'page.10.1 = TMENU', 'page.10.1.NO.wrapItemAndSub = <li>|</li>', 'page.10.1.expAll = 1',
        'page.10.1.USR = 1', 'page.10.1.USR.wrapItemAndSub = <li class="user">|</li>', 'page.10.1.IFSUB = 1', 'page.10.1.IFSUB.wrapItemAndSub = <li class="sub">|</li>',
        'page.10.2 < page.10.1', 'page.10.3 < page.10.1',
    ];

    public static function scenarios(): \Generator
    {
        $steps = [self::get_('/'), self::get_('/', ['time' => 5]), self::get_('/public'), self::get_('/de/'), self::login(), self::get_('/', ['time' => 7]), self::get_('/members', ['time' => 8])];
        $scenario = static fn(array $lines, array $configuration = [], array $sql = []): array => [$steps, $configuration, [...self::MENU, ...$lines], $sql];
        $restricted = static fn(string $options): array => array_merge(...array_map(
            static fn(int $level): array => array_map(static fn(string $line): string => 'page.10.' . $level . '.showAccessRestrictedPages' . $line, explode("\n", $options)),
            [1, 2, 3],
        ));
        yield 'without restricted pages' => $scenario([]);
        foreach ([
            'page' => ' = 2',
            'none' => ' = NONE',
            'parameters' => " = 2\n.addParams = &return_url=###RETURN_URL###&pageId=###PAGE_ID###",
            'attributes' => " = 2\n.ATagParams = class=\"restricted\"",
            'zero' => ' = 0',
            'missing page' => ' = 999',
            'restricted page' => ' = 6',
        ] as $name => $options) {
            yield 'restricted pages: ' . $name => $scenario($restricted($options));
        }
        yield 'restricted pages in the first level only' => $scenario(['page.10.1.showAccessRestrictedPages = 2']);
        yield 'restricted pages with other links on the page' => $scenario([
            ...$restricted(" = 2\n.addParams = &from=menu"), 'config.typolinkLinkAccessRestrictedPages = 8', 'config.typolinkLinkAccessRestrictedPages_addParams = &from=page', 'config.typolinkLinkAccessRestrictedPages.ATagParams = class="page"',
            'page.20 = TEXT', 'page.20.value = Link', 'page.20.typolink.parameter = 3',
        ]);
        foreach ([
            'list' => 'page.10.special = list' . "\n" . 'page.10.special.value = 3,2,6,999',
            'directory' => 'page.10.special = directory' . "\n" . 'page.10.special.value = 1,2',
            'rootline' => 'page.10.special = rootline' . "\n" . 'page.10.special.range = 0|-1',
            'browse' => 'page.10.special = browse' . "\n" . 'page.10.special.items = first|prev|next|last|index|up',
            'updated' => 'page.10.special = updated' . "\n" . 'page.10.special.value = 1' . "\n" . 'page.10.special.maxAge = 0' . "\n" . 'page.10.special.limit = 20',
        ] as $name => $special) {
            yield 'restricted pages of a menu of type ' . $name => $scenario([...explode("\n", $special), ...$restricted(' = 2')]);
        }
        foreach (['2', '0', 'x', '-1', '13', '3', '999'] as $page) {
            yield 'other page ' . $page => $scenario(['page.10.1.overrideId = ' . $page]);
        }
        yield 'other page with a target and a type' => $scenario(['page.10.1.overrideId = 2', 'page.10.1.target = _blank', 'page.10.1.forceTypeValue = 98', 'page.10.1.addParams = &a=b']);
        foreach (['1', 'all', '0'] as $value) {
            foreach ([[], ['FE' => ['hidePagesIfNotTranslatedByDefault' => true]]] as $configuration) {
                yield 'links to the default language: ' . $value . ($configuration ? ' with hidden pages' : '') => $scenario(
                    ['page.10.protectLvar = ' . $value, 'page.10.1.showAccessRestrictedPages = NONE'],
                    $configuration,
                    ['UPDATE pages SET l18n_cfg = 2 WHERE uid IN (2, 5)'],
                );
            }
        }
        yield 'menu as data' => [$steps, [], [
            'page >', 'page = PAGE', 'page.10 = FLUIDTEMPLATE', 'page.10.template = TEXT',
            'page.10.template.value = <f:for each="{menu}" as="item">[{item.title}|{item.link}|{item.target}<f:for each="{item.children}" as="child">({child.title}|{child.link})</f:for>]</f:for>',
            'page.10.dataProcessing.10 = menu', 'page.10.dataProcessing.10.as = menu', 'page.10.dataProcessing.10.levels = 2', 'page.10.dataProcessing.10.expandAll = 1',
            'page.10.dataProcessing.10.showAccessRestrictedPages = 2', 'page.10.dataProcessing.10.protectLvar = all',
        ], []];
    }
}
