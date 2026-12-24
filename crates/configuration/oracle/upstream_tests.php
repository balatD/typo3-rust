<?php

declare(strict_types=1);

/*
 * Runs the upstream unit tests of ExtensionManagementUtility, ExtensionUtility, TcaEnrichment and
 * TcaPreparation with subclasses that record every call: its arguments, the TCA before and after
 * it, or the code of the exception. More cases follow at the end.
 *
 * Usage: Build/Scripts/rustOracle.sh configuration upstream_tests
 */

use TYPO3\CMS\Core\Schema\Struct\SelectItem;

final class Recorder
{
    /** @var array<string, array> */
    public static array $calls = [];

    /**
     * Loads a class as "Original…" and a subclass with its name that records the calls of the methods.
     */
    public static function wrap(string $file, array $methods): void
    {
        $source = file_get_contents($file);
        preg_match('/^namespace (.+);/m', $source, $namespace);
        preg_match('/^(?:final )?(?:readonly )?class (\w+)/m', $source, $class);
        eval(substr(str_replace($class[0], 'class Original' . $class[1], $source), strlen('<?php')));
        $code = '';
        foreach ($methods as $method) {
            preg_match('/^    (?:public|protected) (static )?function ' . $method . '\((.*)\)(: \w+)?$/m', $source, $match);
            $call = ($match[3] ?? '') === ': void' ? '' : 'return ';
            $code .= $match[0] . " {\n" . $call . '\Recorder::call(new \ReflectionMethod(parent::class, "' . $method . '"), func_get_args(), '
                . 'fn(...$arguments) => parent::' . $method . "(...\$arguments));\n}\n";
        }
        $uses = implode("\n", preg_grep('/^use /', explode("\n", $source)));
        eval('namespace ' . $namespace[1] . ";\n" . $uses . "\nclass " . $class[1] . ' extends Original' . $class[1] . " {\n" . $code . '}');
    }

    /**
     * What the method changes.
     */
    private static function state(string $method): array
    {
        if (!in_array($method, ['addTypoScript', 'addTypoScriptSetup', 'addTypoScriptConstants', 'addService', 'configurePlugin'], true)) {
            return $GLOBALS['TCA'] ?? [];
        }
        $conf = $GLOBALS['TYPO3_CONF_VARS'] ?? [];
        return [
            'conf' => [
                'FE' => array_filter($conf['FE'] ?? [], static fn(string $name): bool => str_starts_with($name, 'defaultTypoScript'), ARRAY_FILTER_USE_KEY),
                'EXTCONF' => array_intersect_key($conf['EXTCONF'] ?? [], ['extbase' => true]),
                'T3_SERVICES' => $conf['T3_SERVICES'] ?? [],
            ],
            'services' => $GLOBALS['T3_SERVICES'] ?? [],
        ];
    }

    public static function call(ReflectionMethod $method, array $arguments, Closure $original): mixed
    {
        $named = [];
        foreach ($arguments as $index => $argument) {
            $named[$method->getParameters()[$index]->getName()] = $argument instanceof SelectItem ? $argument->toArray() : $argument;
        }
        $call = [
            'method' => $method->getName(),
            'arguments' => (object)$named,
            'conf' => array_map(static fn(string $group): array => array_filter(
                $GLOBALS['TYPO3_CONF_VARS'][$group] ?? [],
                static fn(string $name): bool => str_ends_with($name, 'file_ext'),
                ARRAY_FILTER_USE_KEY
            ), ['GFX' => 'GFX', 'SYS' => 'SYS']),
            'before' => self::state($method->getName()),
        ];
        try {
            $result = $original(...$arguments);
            $call += ['after' => self::state($method->getName()), 'result' => $result];
            return $result;
        } catch (Throwable $exception) {
            $call += ['code' => $exception->getCode()];
            throw $exception;
        } finally {
            $json = json_encode($call, JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
            self::$calls[md5($json)] = $json;
        }
    }
}

chdir(dirname(__DIR__, 3));
$target = getcwd() . '/' . $argv[1];
require 'vendor/autoload.php';
ini_set('serialize_precision', '-1');
defined('LF') || define('LF', "\n");
Recorder::wrap('typo3/sysext/core/Classes/Utility/ExtensionManagementUtility.php', [
    'addTCAcolumns', 'addToAllTCAtypes', 'addFieldsToPalette', 'addTcaSelectItem', 'addTcaSelectItemGroup', 'addRecordType',
    'addUserSetting', 'addStaticFile', 'executePositionedStringInsertion', 'removeDuplicatesForInsertion',
    'addTypoScript', 'addTypoScriptSetup', 'addTypoScriptConstants', 'addService', 'addPlugin', 'registerPageTSConfigFile',
]);
Recorder::wrap('typo3/sysext/extbase/Classes/Utility/ExtensionUtility.php', ['registerPlugin', 'configurePlugin']);
Recorder::wrap('typo3/sysext/core/Classes/Configuration/Tca/TcaEnrichment.php', ['enrich']);
Recorder::wrap('typo3/sysext/core/Classes/Configuration/Tca/TcaPreparation.php', ['prepare']);

(new PHPUnit\TextUI\Application())->run([
    'phpunit', '-c', 'Build/phpunit/UnitTests.xml', '--no-progress',
    'typo3/sysext/core/Tests/Unit/Utility/ExtensionManagementUtilityTest.php',
    'typo3/sysext/extbase/Tests/Unit/Utility/ExtensionUtilityTest.php',
    'typo3/sysext/core/Tests/Unit/Configuration/Tca/TcaEnrichmentTest.php',
    'typo3/sysext/core/Tests/Unit/Configuration/Tca/TcaPreparationTest.php',
]);

// What upstream does not test
$tca = [
    'be_users' => ['columns' => ['name' => ['config' => ['type' => 'input']]]],
    'pages' => ['columns' => ['title' => ['config' => ['type' => 'input']]]],
    'sys_template' => ['columns' => ['title' => ['config' => ['type' => 'input']]]],
    'tt_content' => [
        'ctrl' => ['type' => 'CType', 'typeicon_classes' => ['default' => 'x']],
        'columns' => [
            5 => ['label' => 'five'],
            'CType' => ['config' => [
                'type' => 'select',
                'items' => [3 => ['label' => 'A', 'value' => 'a'], 7 => ['label' => 'B', 'value' => 'b', 'group' => 'x'], 9 => ['label' => 'Empty', 'value' => '']],
                'itemGroups' => ['x' => 'X', 10 => 'Ten', 'y' => 'Y'],
            ]],
        ],
        'types' => [
            'a' => ['showitem' => ' --div--;general, CType, header;Label, --palette--;Names;names, body, '],
            'b' => ['showitem' => 'CType,--palette--;;names,--palette--;;1,headers'],
            'header' => ['showitem' => 'header,--palette--;;headers, bodytext'],
            2 => ['showitem' => ''],
            'zero' => ['showitem' => 'CType, --palette--;;0'],
            'none' => ['columnsOverrides' => []],
        ],
        'palettes' => [
            'names' => ['showitem' => 'first;First, --linebreak--, last'],
            'headers' => ['showitem' => 'header, subheader'],
            1 => ['showitem' => 'body, a.b'],
            0 => ['showitem' => 'only'],
            'empty' => ['label' => 'Empty'],
        ],
    ],
];
$calls = [
    ['addTCAcolumns', 'tt_content', [7 => ['label' => 'seven'], 'CType' => ['label' => 'replaced'], 'new' => []]],
    ['addTCAcolumns', 'missing', ['new' => []]],
    ['addUserSetting', 'realName', ['inheritFromParent' => true]],
    ['addUserSetting', 'name', ['label' => 'x'], 'after:nothing'],
    ['addStaticFile', 'my_ext', 'Configuration/Typo,Script/', ' Title '],
    ['addStaticFile', '', 'x', 'y'],
    ['addStaticFile', 'my_ext', '0', 'y'],
    ['addRecordType', ['label' => 'N', 'value' => 'n', 'icon' => 'i', 'iconOverlay' => 'o', 'description' => 'd', 'group' => ''], ', header, body ,', ['showitem' => 'x', 'columnsOverrides' => []], 'before:b'],
    ['addRecordType', ['label' => 'N', 'value' => 7, 'icon' => '0'], ' ', [], 'after'],
    ['addRecordType', ['Old', 'old', 'icon', 'group', 'text'], 'a,--div--;core.form.tabs:extended,b', [], 'replace:x'],
    ['addRecordType', ['label' => 'N', 'value' => 'n'], 'a', [], 'below:b'],
    ['addRecordType', ['label' => 'N', 'value' => 'n'], 'a', [], '', 'be_users'],
    ['addTcaSelectItem', 'tt_content', 'CType', ['label' => 'N', 'value' => 'n'], '', 'after'],
    ['addTcaSelectItem', 'tt_content', 'CType', ['label' => 'N', 'value' => 'n'], 'X', 'before'],
    ['addTcaSelectItem', 'tt_content', 'CType', ['label' => 'N', 'value' => 'n', 'group' => null], 'x', 'before'],
];
foreach (['', 'top', 'bottom', 'before:y', 'after:x', 'after:10', 'before:missing', 'after', 'other', null] as $position) {
    $calls[] = ['addTcaSelectItemGroup', 'tt_content', 'CType', 'new', 'New', $position];
}
$calls[] = ['addTcaSelectItemGroup', 'tt_content', 'CType', '12', 'Twelve', 'top'];
$calls[] = ['addTcaSelectItemGroup', 'tt_content', 'CType', 'x', 'Again', 'top'];
$positions = [
    '', 'after:header', 'before:header', 'replace:header', 'after:last', 'before:last', 'replace:last', 'replace:first', 'after:body', 'replace:body',
    'after:a.b', 'after:palette:names', 'before:palette:1', 'after:--palette--;;names', 'after:--palette--;Names;names', 'replace:--palette--;;names',
    'before:--div--;general', 'after:missing', 'replace:missing', 'other:header', 'after:', 'after: header ', 'after:general', 'after:only',
];
foreach ($positions as $position) {
    foreach (['new', 'last, header, --linebreak--, new;Label, --linebreak--, new', '--palette--;;new', 'cost $1 \\2 ${3}', 'header', ' '] as $fields) {
        $calls[] = ['addToAllTCAtypes', 'tt_content', $fields, '', $position];
        $calls[] = ['addFieldsToPalette', 'tt_content', 'names', $fields, $position];
    }
    $calls[] = ['addToAllTCAtypes', 'tt_content', 'new', 'a, 2,none', $position];
    $calls[] = ['addFieldsToPalette', 'tt_content', 'fresh', 'x, x, --linebreak--, --linebreak--, y;Label, y', $position];
}
$calls[] = ['addFieldsToPalette', 'missing', 'fresh', 'x'];
foreach ([['label' => 'A', 'value' => 'a', 'icon' => 'i'], ['New', 'new', 'icon', 'group'], ['label' => 'N', 'value' => 5, 'icon' => '0', 'description' => ['x']], ['label' => 'N']] as $item) {
    $calls[] = ['addPlugin', $item];
    $calls[] = ['addPlugin', $item, 'FILE:EXT:x/y.xml'];
}
array_push(
    $calls,
    ['registerPageTSConfigFile', 'my_ext', 'Configuration/Page,/a.tsconfig', ' Title '],
    ['registerPageTSConfigFile', '', 'x', 'y'],
    ['registerPageTSConfigFile', 'my_ext', '0', 'y'],
    ['registerPageTSConfigFile', 'my_ext', 'x', 'y', 'no pages'],
);
$calls[] = ['addToAllTCAtypes', 'missing', 'x'];
foreach ($calls as $arguments) {
    $method = array_shift($arguments);
    $GLOBALS['TCA'] = $tca;
    if (end($arguments) === 'no pages') {
        unset($GLOBALS['TCA']['pages']);
        array_pop($arguments);
    }
    try {
        TYPO3\CMS\Core\Utility\ExtensionManagementUtility::$method(...$arguments);
    } catch (InvalidArgumentException|RuntimeException|TypeError) {
    }
}
$plugins = [
    ['my_ext', 'Pi1', 'Title'], ['My Ext', 'pi1', '', null, null], ['my_ext', 'a_b', '0', '', 'forms', 'Text', 'FILE:x.xml'],
    ['MyExt', 'Pi1', 'T', 'i', 'g', 'd', 'FILE:x.xml'], ['', 'Pi1', 'T'], ['x', '', 'T'],
];
foreach ($plugins as $arguments) {
    // The second call finds the item
    foreach ([$tca, null] as $before) {
        $GLOBALS['TCA'] = $before ?? $GLOBALS['TCA'];
        try {
            TYPO3\CMS\Extbase\Utility\ExtensionUtility::registerPlugin(...$arguments);
        } catch (InvalidArgumentException) {
        }
    }
}

// Tables of one column each, and a content table whose system fields are spread
$enrichment = [];
$ctrl = [
    'languageField' => 'lang', 'transOrigPointerField' => 'parent', 'transOrigDiffSourceField' => 'diff', 'translationSource' => 'source', 'editlock' => 'lock',
    'descriptionColumn' => 'text', 'enablecolumns' => ['disabled' => 'off', 'starttime' => 'from', 'endtime' => 'to', 'fe_group' => 'groups'],
];
foreach ([$ctrl, ['languageField' => 'lang'], ['transOrigPointerField' => 'parent', 'languageField' => ''], ['editlock' => '', 'descriptionColumn' => '0']] as $index => $settings) {
    $enrichment['t' . $index] = ['ctrl' => $settings, 'columns' => ['off' => ['label' => 'own'], 'lock' => 'broken']];
}
(new TYPO3\CMS\Core\Configuration\Tca\TcaEnrichment())->enrich($enrichment);

$showitems = [
    '--div--;core.form.tabs:general, --palette--;;general, header, --div--;Own, body, --div--;core.form.tabs:extended, extra, more',
    '--div--;Own, --palette--;Label;general, CType;Label, lang;x, body, off, --div--;core.form.tabs:extended, extra, --div--;Last, last, --div--;core.form.tabs:extended, late',
    '--div--;LLL:EXT:core/Resources/Private/Language/Form/locallang_tabs.xlf:extended, body, --palette--;Label, --palette--;Label;own',
    '', 'text', 'body;Label;x, body', '--div--;core.form.tabs:general, --div--;Own, body',
];
$palettes = [
    ['general' => 'CType, colPos;x', 'language' => 'lang, parent', 'hidden' => 'off;Label', 'access' => 'from, to, groups, lock', 'own' => 'lang, body, --linebreak--, text;Label', 'empty' => ''],
    ['general' => 'CType', 'language' => 'lang', 'access' => 'from, to'],
];
$controls = [$ctrl, [], ['languageField' => 'lang'], ['languageField' => 'lang', 'transOrigPointerField' => '0'], ['editlock' => 'lock'], ['editlock' => '0'],
    ['enablecolumns' => ['disabled' => 'off']], ['enablecolumns' => ['endtime' => 'to', 'other' => 'more']], ['type' => ''], ['descriptionColumn' => 'text']];
foreach ($controls as $settings) {
    foreach ($palettes as $palette) {
        (new TYPO3\CMS\Core\Configuration\Tca\TcaPreparation())->prepare(['tt_content' => [
            'ctrl' => $settings + ['type' => 'CType'],
            'types' => array_map(static fn(string $showitem): array => ['showitem' => $showitem], $showitems) + ['none' => []],
            'palettes' => array_map(static fn(string $showitem): array => ['showitem' => $showitem], $palette),
        ]]);
    }
}
$configurations = [
    'category' => [['relationship' => 'manyToMany', 'MM_match_fields' => ['a' => 'b'], 'maxitems' => '0'], ['size' => 3, 'default' => 5, 'foreign_table_where' => ''], ['relationship' => 'oneToMany', 'maxitems' => 2], ['relationship' => 'oneToMany', 'maxitems' => 1], ['relationship' => 'oneToOne', 'maxitems' => '2'], ['relationship' => 'x']],
    'file' => [['allowed' => ['common-image-types', 'gif', 'gif'], 'disallowed' => 'common-media-types, common-text-types, x'], ['allowed' => '0', 'relationship' => 'manyToOne', 'foreign_table' => 'x', 'foreign_match_fields' => ['fieldname' => 'own']]],
    'inline' => [['overrideChildTca' => ['columns' => ['a' => ['config' => ['allowed' => 'b, b']], 'c' => []], 'types' => ['d' => ['config' => ['disallowed' => 'common-image-types']]]], 'relationship' => 'oneToOne', 'maxitems' => 9]],
    'select' => [['renderType' => 'selectSingle', 'foreign_table' => 'x', 'MM' => 'y'], ['renderType' => 'selectSingle', 'foreign_table' => 'x', 'maxitems' => 5], ['renderType' => 'selectTree', 'foreign_table' => 'x']],
    'email' => [['softref' => 'x']],
    'link' => [[]],
];
foreach ($configurations as $type => $variants) {
    foreach ($variants as $configuration) {
        foreach ([false, true] as $isFlexForm) {
            foreach (['foo', 'sys_category'] as $table) {
                try {
                    (new TYPO3\CMS\Core\Configuration\Tca\TcaPreparation())->prepare([
                        'pages' => ['ctrl' => ['defaultAllowedRecordTypes' => ['a', $table, 'a']]],
                        $table => [
                            'ctrl' => ['security' => ['ignorePageTypeRestriction' => true]],
                            'columns' => ['field' => ['config' => ['type' => $type] + $configuration], 3 => ['label' => 'x', 'exclude' => false, 'config' => ['type' => $type] + $configuration]],
                            'types' => [['columnsOverrides' => ['field' => ['config' => $configuration], 'x' => []]]],
                        ],
                    ], $isFlexForm);
                } catch (RuntimeException) {
                }
            }
        }
    }
}

$service = ['title' => 'T', 'subtype' => 'a, b,,a', 'available' => true, 'priority' => 50, 'quality' => 5, 'os' => '', 'className' => 'C'];
$services = [
    ['x', '', 'k', $service], ['x', '0', 'k', $service], ['x', 'auth', 'k', $service], ['x', 'auth', 'k', ['priority' => 500, 'subtype' => ''] + $service],
    ['x', 'auth', '5', ['priority' => -1, 'os' => 'win'] + $service], ['x', 'auth', 'k', ['os' => 'Win, unix'] + $service], ['x', 'auth', 'k', ['os' => 'WIN', 'available' => false] + $service],
    ['x', 'auth', 'k', ['os' => 'WIN', 'available' => 0] + $service], ['x', 'auth', 'changed', $service], ['x', 'auth', 'disabled', $service], ['x', 'auth', 'no array', $service],
];
foreach ([[], ['auth' => ['other' => ['a' => 1], 'k' => ['old' => true]]]] as $before) {
    foreach ($services as $arguments) {
        $GLOBALS['TYPO3_CONF_VARS'] = ['T3_SERVICES' => ['auth' => [
            'changed' => ['priority' => 200, 'own' => [1], 'os' => 'WIN', 'subtype' => 'z'], 'disabled' => ['available' => false, 'extKey' => 'y'], 'no array' => 'x',
        ]]];
        $GLOBALS['T3_SERVICES'] = $before;
        try {
            TYPO3\CMS\Core\Utility\ExtensionManagementUtility::addService(...$arguments);
        } catch (InvalidArgumentException) {
        }
    }
}
$frontends = [
    [], ['defaultTypoScript_setup' => 'a', 'defaultTypoScript_constants' => 'b'], ['defaultTypoScript_setup' => '0', 'defaultTypoScript_setup.' => ['siteSets' => 's', 'defaultContentRendering' => 'r', 43 => 'x']],
    ['defaultTypoScript_constants' => null, 'defaultTypoScript_constants.' => ['siteSets' => '']],
];
$plugins = [
    ['my_ext', 'Pi1', ['Vendor\\MyExt\\Controller\\ItemController' => 'list, show,,', 'Vendor\\Controller\\Sub\\OtherController' => ['a'], 'NoSuffix' => ['x']], ['NoSuffix' => 'x', 'Unknown' => 'y', 'Vendor\\MyExt\\Controller\\ItemController' => '']],
    ['My Ext_two', 'pi_1', ['\\Controller' => 'a', 'Controller' => 'b', 'AController' => 'c', '\\BController' => 'd', 'X\\Controller\\Y\\Controller\\Controller' => 'e', 'Controller\\ZController' => 'f'], [], 'CType'],
    ['MyExt', 'Pi1', ['X' => 'a'], ['X' => []], null], ['MyExt', 'Pi1', ['X' => 'a'], [], 'list_type'], ['', 'Pi1', []], ['x', '0', []],
    ['über_ext', 'P', []],
];
foreach ($frontends as $frontend) {
    foreach ([0, '', '0', 43, '43', '043', ' 43', '43 ', '43x', 42, 'defaultContentRendering', 'other'] as $afterStaticUid) {
        $GLOBALS['TYPO3_CONF_VARS'] = ['FE' => $frontend];
        TYPO3\CMS\Core\Utility\ExtensionManagementUtility::addTypoScript('my_ext', 'setup', "a = 1\n", $afterStaticUid);
    }
    foreach ([['x', 'constants', 'a', 0, false], ['x', 'constants', 'b'], ['x', 'other', 'c']] as $arguments) {
        $GLOBALS['TYPO3_CONF_VARS'] = ['FE' => $frontend];
        try {
            TYPO3\CMS\Core\Utility\ExtensionManagementUtility::addTypoScript(...$arguments);
        } catch (InvalidArgumentException) {
        }
    }
    foreach (['addTypoScriptSetup', 'addTypoScriptConstants'] as $method) {
        foreach ([['new'], ["\nnew\n", false], ['']] as $arguments) {
            $GLOBALS['TYPO3_CONF_VARS'] = ['FE' => $frontend];
            TYPO3\CMS\Core\Utility\ExtensionManagementUtility::$method(...$arguments);
        }
    }
    foreach ($plugins as $arguments) {
        $GLOBALS['TYPO3_CONF_VARS'] = ['FE' => $frontend, 'EXTCONF' => ['extbase' => ['extensions' => ['MyExt' => ['plugins' => ['Pi1' => ['controllers' => ['X' => ['old' => 1], 'Y' => ['b']]]]]]]]];
        try {
            TYPO3\CMS\Extbase\Utility\ExtensionUtility::configurePlugin(...$arguments);
        } catch (InvalidArgumentException) {
        }
    }
}

file_put_contents($target, "[\n" . implode(",\n", Recorder::$calls) . "\n]\n");
echo count(Recorder::$calls), " calls\n";
