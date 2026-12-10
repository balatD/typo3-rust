<?php

/*
 * Records what the upstream code makes of every XLIFF file of the repository and of the crafted
 * files in Xliff/: the catalogue of XliffLoader (with and without requireApprovedLocalizations),
 * the array of the deprecated XliffParser, plus TranslationDomainResolver, Locale, Locales and
 * LocalizationFactory::parseIcuPlural() on hand-written inputs.
 *
 * Usage: Build/Scripts/rustOracle.sh localization
 */

use TYPO3\CMS\Core\Localization\Loader\XliffLoader;
use TYPO3\CMS\Core\Localization\Locale;
use TYPO3\CMS\Core\Localization\Locales;
use TYPO3\CMS\Core\Localization\LocalizationFactory;
use TYPO3\CMS\Core\Localization\Parser\XliffParser;
use TYPO3\CMS\Core\Localization\TranslationDomainResolver;

$root = dirname(__DIR__, 3);
require $root . '/vendor/autoload.php';
chdir($root);
ini_set('memory_limit', '4G');

$warnings = [];
set_error_handler(static function (int $level, string $message) use (&$warnings): bool {
    if ($level === E_USER_DEPRECATED || $level === E_DEPRECATED || !(error_reporting() & $level)) {
        return true;
    }
    $warnings[] = $message;
    return true;
});

$pairs = static function (array $array) use (&$pairs): array {
    $result = [];
    foreach ($array as $key => $value) {
        $result[] = [(string)$key, is_array($value) ? $pairs($value) : $value];
    }
    return $result;
};
$error = static fn(\Throwable $e): array => ['class' => $e::class, 'code' => $e->getCode()];

$corpus = [];
foreach (['typo3', 'vendor', 'crates'] as $directory) {
    $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($directory, \FilesystemIterator::SKIP_DOTS));
    foreach ($iterator as $file) {
        if (strtolower($file->getExtension()) === 'xlf') {
            $corpus[] = $file->getPathname();
        }
    }
}
sort($corpus, SORT_STRING);

$resources = $corpus;
$resources[] = '<?xml version="1.0"?><xliff version="1.2" xmlns="urn:oasis:names:tc:xliff:document:1.2"><file><body><trans-unit id="inline"><source>XML content as resource</source></trans-unit></body></file></xliff>';
$resources[] = '<?xml version="1.0"?><xliff version="2.0" xmlns="urn:oasis:names:tc:xliff:document:2.0" srcLang="en"><file id="f"><unit id="inline"><segment><source>XLIFF 2 content</source></segment></unit></file></xliff>';
$resources[] = '<?xml version="1.0"?><broken>';
$resources[] = '<?xml-stylesheet href="x"?><xliff/>';
$resources[] = 'crates/localization/oracle/Xliff/does-not-exist.xlf';
$resources[] = 'crates/localization/oracle/Xliff';
$resources[] = '<xliff version="1.2"/>';
$resources[] = '/non/existent/file.xlf';

$load = static function (string $resource, bool $requireApproved) use (&$warnings, $pairs, $error): array {
    $GLOBALS['TYPO3_CONF_VARS']['LANG']['requireApprovedLocalizations'] = $requireApproved;
    $warnings = [];
    libxml_clear_errors();
    $result = [];
    try {
        $result['messages'] = $pairs((new XliffLoader())->load($resource, 'de', 'oracle')->all('oracle'));
    } catch (\Throwable $e) {
        $result['error'] = $error($e);
    }
    $result['warnings'] = $warnings;
    return $result;
};
$loader = [];
foreach ($resources as $resource) {
    $approved = $load($resource, true);
    $unapproved = $load($resource, false);
    // Without requireApprovedLocalizations only differences are recorded.
    $loader[] = ['resource' => $resource, 'approved' => $approved, 'unapproved' => $unapproved === $approved ? null : $unapproved];
}

$parser = new class () extends XliffParser {
    public function parse(string $xml, string $languageKey): array
    {
        $this->languageKey = $languageKey;
        $root = @simplexml_load_string($xml, \SimpleXMLElement::class, LIBXML_NOWARNING);
        if ($root === false) {
            throw new \RuntimeException('Invalid XML', 1278155988);
        }
        return $this->doParsingFromRoot($root);
    }
};
$legacy = [];
foreach (array_filter($corpus, static fn(string $file): bool => str_contains($file, '/Tests/') || str_starts_with($file, 'crates/')) as $file) {
    foreach (['default', 'de'] as $languageKey) {
        foreach ([true, false] as $requireApproved) {
            $GLOBALS['TYPO3_CONF_VARS']['LANG']['requireApprovedLocalizations'] = $requireApproved;
            $warnings = [];
            $case = ['file' => $file, 'languageKey' => $languageKey, 'requireApproved' => $requireApproved];
            try {
                $case['parsed'] = $pairs($parser->parse((string)file_get_contents($file), $languageKey));
            } catch (\Throwable $e) {
                $case['error'] = $error($e);
            }
            $case['warnings'] = $warnings;
            $legacy[] = $case;
        }
    }
}

$references = [];
foreach ($corpus as $file) {
    if (preg_match('#^typo3/sysext/([^/]+)/(.+)$#', $file, $matches)) {
        $references[] = 'EXT:' . $matches[1] . '/' . $matches[2];
    } elseif (preg_match('#/Extensions/([^/]+)/(.+)$#', $file, $matches)) {
        $references[] = 'EXT:' . $matches[1] . '/' . $matches[2];
    }
    $references[] = basename($file);
}
array_push(
    $references,
    'EXT:foo/de.locallang.xlf',
    'EXT:foo/Resources/Private/Language/de-AT.locallang_db.xlf',
    'EXT:foo/Resources/Private/Language/de_AT.Form/locallang.xlf',
    'EXT:foo/Resources/Private/Language/SudoMode/MyFile-name.xlf',
    'EXT:foo/Resources/Private/Language/locallang_SudoMode.xlf',
    'EXT:foo/Resources/Private/Language/locallang_.xlf',
    'EXT:foo/Resources/Private/Language/locallang.XLF',
    'EXT:foo/Resources/Private/Language/locallang',
    'EXT:foo/Resources/Private/Language/locallang.xlf.bak',
    'EXT:foo/Resources/Private/Language/ABCDef.xlf',
    'EXT:foo/Resources/Private/Language/aBCd9E.xlf',
    'EXT:foo/Resources/Private/Language/',
    'EXT:foo/Configuration/Sets/MySet/labels.xlf',
    'EXT:foo/Configuration/Sets/my-set/labels.xlf',
    'EXT:foo/Configuration/Sets/MySet/Sub/labels.xlf',
    'EXT:foo/Configuration/Sets/MySet/de.labels.xlf',
    'EXT:foo/Configuration/Sets/MySet/other.xlf',
    'EXT:foo/ContentBlocks/ContentElements/simple-relation/language/labels.xlf',
    'EXT:foo/Other/Path/locallang_x.xlf',
    'EXT:foo/locallang.xlf',
    'EXT:foo/xx.yy.zz',
    'EXT:foo/',
    'EXT:foo',
    'EXT:/x.xlf',
    'EXT:my_ext/Resources/Private/Language/db.xlf',
    'EXT:my_ext/Resources/Private/Language/de.db.xlf',
    'EXT:my_ext/Resources/Private/Language/en_AUS.locallang.xlf',
    'EXT:my_ext/Resources/Private/Language/en_aus.locallang.xlf',
    'EXT:my_ext/Resources/Private/Language/en_[`.locallang.xlf',
    "EXT:my_ext/Resources/Private/Language/locallang.xlf\n",
    'LLL:EXT:core/Resources/Private/Language/locallang.xlf',
    'core.messages',
    'core.messages:key',
    'Core.messages',
    'core',
    'core.',
    '.core',
    'core..messages',
    "core.messages\n",
    'core.form.tabs',
    'core-ext.messages',
    'typo3conf/ext/foo/Resources/Private/Language/locallang.xlf',
    '/var/www/html/locallang.xlf',
    'de.locallang.xlf',
    'de_AT.locallang.xlf',
    'en_AUS.locallang.xlf',
    'fr-CA.messages.xlf',
    'locallang.xlf',
    'db.xlf',
    'de.db.xlf',
    'De.db.xlf',
    'de.xlf',
    'de..xlf',
    'abc.def.xlf',
    'de_A.locallang.xlf',
    'de-ABCD.locallang.xlf',
    '',
    '.',
    '.xlf',
    'file.tar.gz',
    'file.Xlf',
    'file.x-lf',
);
$domainResolver = new TranslationDomainResolver();
$domains = [];
foreach (array_values(array_unique($references)) as $reference) {
    $domains[] = [
        'input' => $reference,
        'domain' => $domainResolver->mapFileNameToDomain($reference),
        'withoutExtension' => $domainResolver->getFileReferenceWithoutExtension($reference),
        'locale' => $domainResolver->getLocaleFromLanguageFile($reference),
        'valid' => $domainResolver->isValidDomainName($reference),
    ];
}

$localeInputs = [
    'en', 'de', 'de_DE', 'de-de', 'DE_de', 'de_DE.UTF-8', 'de_DE.utf8@euro', 'de_DE@euro', 'sr-latn-rs', 'sr_Latn_RS',
    'zh_Hans_CN', 'zh-hant', 'C', 'c', 'POSIX', 'posix', 'C.UTF-8', 'POSIX@mod', 'default', '', 'x-0', 'de-0', '0',
    'de-ch-x', 'de-Latn', 'de--CH', 'de-', '-de', 'ar', 'ar_EG', 'uz-AF', 'uz_af', 'uz-Latn-AF', 'he-IL', '.UTF-8',
    'a@b@c', 'a.b.c', 'en-US-POSIX', 'fr-CA', 'pt_BR', 'en_US.ISO-8859-1', 'de_AT.UTF-8@euro', 'tlh', 'de-12345',
    'eN', 'zh_HANS_CN', 'zh_HANS', 'en-US', 'fr_CA', 'de-AT',
];
$locales = [];
foreach ($localeInputs as $input) {
    foreach ([null, [], ['default', 'de_AT', 'fr'], ['en-UK', 'en']] as $dependencies) {
        $locale = new Locale($input, $dependencies);
        $locales[] = [
            'input' => $input,
            'dependencies' => $dependencies,
            'name' => $locale->getName(),
            'languageCode' => $locale->getLanguageCode(),
            'script' => $locale->getLanguageScriptCode(),
            'country' => $locale->getCountryCode(),
            'codeSet' => $locale->getPosixCodeSet(),
            'posix' => $locale->posixFormatted(),
            'rtl' => $locale->isRightToLeftLanguageDirection(),
            'resolvedDependencies' => array_values($locale->getDependencies()),
            'hasResolvedDependencies' => $locale->hasResolvedDependencies(),
        ];
    }
}

$localesConfigurations = [
    'default' => ['user' => [], 'dependencies' => [], 'available' => []],
    'custom' => [
        'user' => ['fr-CG' => 'French (Congo)', 'de' => 'Overridden German', '123' => 'Numeric', 'xx_YY' => 'Custom', '' => 'Empty'],
        'dependencies' => ['de-CH' => ['fr', 'es'], 'lb' => [1 => 'fr'], 'xx_YY' => ['de_AT'], 'de_AT' => ['de', 'en'], 'it' => ['de']],
        'available' => ['de', '', 'fr', '0', 'da'],
    ],
    'replaced' => ['user' => [], 'dependencies' => ['lb' => ['fr'], 'de' => ['lb']], 'available' => ['lb']],
];
$languageKeys = ['en', 'default', 'de', 'de_AT', 'de-AT', 'de_CH', 'de-CH', 'fr_CA', 'fr-CA', 'fr-CG', 'fr_CG', 'lb', 'lb_LU',
    'pt_BR', 'pt-BR', 'zh_Hans_CN', 'zh-Hans-CN', 'en_US', 'en-US', 'en_GB.UTF-8', 'de.UTF-8', '.de', 'xx', 'xx_YY', 'xx-YY',
    '_de', 'de_', '', '123', 'it', 'it_CH', 'en-de', 'de_DE_x', 'DE', 'de.locallang'];
$acceptLanguages = [
    'de-DE,de;q=0.8,en-US;q=0.6,en;q=0.4', 'en-US;q=0.8,en;q=0.6;de-DE,de;q=0.4', 'fr-CA;q=0.8,en;q=0.6;de-DE,de;q=0.4',
    'zh-CN,en-US;q=0.5,en;q=0.3', 'zh-Hans-CN,zh-Hans;q=0.8,en-US;q=0.5,en;q=0.3', '', 'xx', 'xx-YY,de;q=0.1',
    'de;q=0.5,fr;q=0.5', 'fr;q=0.5,de;q=0.5', 'da;q=abc,nl', 'pt-BR', 'pt-PT', 'fr-CG', ' de , fr ', 'en-GB;q=1.0,de;q=1',
    'de;q=0.1;q=0.9,it', 'sv;q=-1,no', 'DE', 'de-de', 'zh-HK,zh', 'lb;q=0.9,de',
];
$localesResults = [];
foreach ($localesConfigurations as $name => $configuration) {
    $GLOBALS['TYPO3_CONF_VARS']['SYS']['localization']['locales'] = ['user' => $configuration['user'], 'dependencies' => $configuration['dependencies']];
    $GLOBALS['TYPO3_CONF_VARS']['LANG']['availableLocales'] = $configuration['available'];
    $subject = new Locales();
    $result = [
        'name' => $name,
        'configuration' => [
            'user' => $pairs($configuration['user']),
            'dependencies' => $pairs($configuration['dependencies']),
            'available' => $configuration['available'],
        ],
        'locales' => array_map('strval', $subject->getLocales()),
        'languages' => $pairs($subject->getLanguages()),
        'activeLanguages' => $subject->getActiveLanguages(),
        'keys' => [],
        'accept' => [],
    ];
    foreach ($languageKeys as $key) {
        $locale = $subject->createLocale($key);
        $result['keys'][] = [
            'key' => $key,
            'valid' => $subject->isValidLanguageKey($key),
            'dependencies' => array_values($subject->getLocaleDependencies($key)),
            'locale' => $locale->getName(),
            'localeDependencies' => array_values($locale->getDependencies()),
            'resolved' => $locale->hasResolvedDependencies(),
        ];
    }
    foreach ($acceptLanguages as $header) {
        $result['accept'][] = [$header, $subject->getPreferredClientLanguage($header)];
    }
    $localesResults[] = $result;
}

$factory = (new \ReflectionClass(LocalizationFactory::class))->newInstanceWithoutConstructor();
$parseIcuPlural = new \ReflectionMethod(LocalizationFactory::class, 'parseIcuPlural');
$icuInputs = [];
foreach ($loader as $case) {
    foreach ([...$case['approved']['messages'] ?? [], ...$case['unapproved']['messages'] ?? []] as [, $value]) {
        if (is_string($value) && str_contains($value, '{0, plural,')) {
            $icuInputs[] = $value;
        }
    }
}
array_push(
    $icuInputs,
    '{0, plural, one {a} other {b}}',
    '{0, plural, one {a}}',
    '{0, plural, other {b} one {a}}',
    '{0, plural, few {x} many {y} one {a} other {b}}',
    '{0, plural, one {} other {b}}',
    "{0, plural, one {a\nb} other {c}}",
    "{0, plural, one {a} other {b}}\n",
    '{0, plural, one {a} other {b}} trailing',
    '{0, plural,}',
    '{0, plural, one{a}other{b}}',
    '{0, plural, one {a {nested}} other {b}}',
    'prefix {0, plural, one {a} other {b}}',
    '{0, plural, =0 {none} one {a} other {b}}',
);
$icu = [];
foreach (array_values(array_unique($icuInputs)) as $input) {
    $icu[] = [$input, $pairs($parseIcuPlural->invoke($factory, $input))];
}

$json = json_encode(
    ['loader' => $loader, 'legacy' => $legacy, 'domains' => $domains, 'locales' => $locales, 'localesConfigurations' => $localesResults, 'icuPlurals' => $icu],
    JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_INVALID_UTF8_SUBSTITUTE | JSON_THROW_ON_ERROR
);
file_put_contents($argv[1], $json . "\n");
echo count($loader), ' loader cases, ', count($legacy), ' legacy parser cases, ', count($domains), ' domain cases, ',
    count($locales), ' locales, ', count($localesResults), ' Locales configurations, ', count($icu), " ICU plurals\n";
