<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleSeo;

use TYPO3\CMS\Core\Attribute\AsEventListener;
use TYPO3\CMS\Frontend\Event\ModifyHrefLangTagsEvent;
use TYPO3\CMS\Seo\Event\ModifyUrlForCanonicalTagEvent;

/**
 * `EXTCONF/rust_oracle_seo` says what the listeners do: "describe" puts what the events have into the
 * tags, "remove" empties them.
 */
final class Listeners
{
    #[AsEventListener('rust-oracle-seo/canonical')]
    public function canonical(ModifyUrlForCanonicalTagEvent $event): void
    {
        $mode = $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['rust_oracle_seo'] ?? '';
        if ($mode === 'remove') {
            $event->setUrl('');
        }
        if ($mode === 'describe') {
            $exception = $event->getCanonicalGenerationDisabledException();
            $event->setUrl('https://described.example/?' . http_build_query([
                'url' => $event->getUrl(),
                'page' => $event->getPage()->getPageId(),
                'uid' => $event->getPage()->getUid(),
                'title' => $event->getPage()->get('title'),
                'code' => $exception?->getCode(),
                'message' => $exception?->getMessage(),
                'request' => (string)$event->getRequest()->getUri(),
            ]));
        }
    }

    #[AsEventListener('rust-oracle-seo/hreflang', after: 'typo3-seo/hreflangGenerator')]
    public function hrefLang(ModifyHrefLangTagsEvent $event): void
    {
        $mode = $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['rust_oracle_seo'] ?? '';
        if ($mode === 'remove') {
            $event->setHrefLangs([]);
        }
        if ($mode === 'describe') {
            $event->addHrefLang('xx-<"&>', 'https://described.example/?a=1&b="' . count($event->getHrefLangs()));
            $event->addHrefLang('yy', (string)$event->getRequest()->getUri());
        }
    }
}
