<?php

declare(strict_types=1);

use TYPO3\CMS\Core\Security\ContentSecurityPolicy as Csp;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\Directive;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\HashProxy;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\HashType;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\HashValue;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\Mutation;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\MutationCollection;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\MutationMode;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\RawValue;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\Scope;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\SourceKeyword;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\SourceScheme;
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\UriValue;
use TYPO3\CMS\Core\Type\Map;

if (!class_exists(Map::class) || !enum_exists(Directive::class)) {
    return [];
}

$hosts = [new UriValue('https://*.example.com'), new UriValue('*.example.org'), new UriValue('cdn.example.org/path/')];
$shared = new MutationCollection(
    new Mutation(MutationMode::Set, Directive::DefaultSrc, SourceKeyword::self),
    new Mutation(MutationMode::Extend, Directive::ImgSrc, SourceScheme::data, SourceScheme::https, ...$hosts),
    new Mutation(MutationMode::Append, Directive::ScriptSrc, SourceKeyword::nonceProxy, SourceKeyword::strictDynamic),
    new Mutation(MutationMode::Reduce, Directive::ScriptSrc, SourceKeyword::unsafeInline),
    new Mutation(MutationMode::Remove, Directive::MediaSrc),
    new Mutation(MutationMode::InheritOnce, Directive::FontSrc),
    // Everything before 'none' is dropped
    new Mutation(MutationMode::Set, Directive::ObjectSrc, new UriValue('https://a.example'), SourceKeyword::none),
);

return Map::fromEntries(
    [Scope::frontend(), $shared],
    [Scope::frontendSiteIdentifier('main'), new Csp\MutationCollection(
        new Mutation(MutationMode::Extend, Directive::FrameSrc, new RawValue('mailto:')),
        new Mutation(
            MutationMode::Extend,
            Directive::StyleSrcElem,
            HashValue::hash('body {}'),
            HashValue::hash('body {}', HashType::sha512),
            HashValue::create('47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU='),
            HashProxy::urls('https://a.example/a.css', 'https://a.example/b.css')->withType(HashType::sha384),
            HashProxy::resource('EXT:core/Resources/Public/JavaScript/Contrib/es-module-shims.js'),
        ),
    )],
    [Scope::from('backend'), new MutationCollection()],
    [Scope::from('frontend.other'), $shared],
);
