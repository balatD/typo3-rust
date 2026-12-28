<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleRedirects;

use TYPO3\CMS\Core\Attribute\AsEventListener;
use TYPO3\CMS\Redirects\Event\BeforeRedirectMatchDomainEvent;
use TYPO3\CMS\Redirects\Event\ModifyRedirectManagementControllerViewDataEvent;
use TYPO3\CMS\Redirects\Event\RedirectIntegrityCheckEvent;
use TYPO3\CMS\Redirects\Event\RedirectWasHitEvent;

/**
 * Answers paths below "/listener", so that the other requests show the extension alone. The Rust side is in
 * `crates/redirects/tests/listeners/mod.rs`.
 */
final class Listeners
{
    #[AsEventListener('rust-oracle-redirects-match')]
    public function match(BeforeRedirectMatchDomainEvent $event): void
    {
        $redirect = ['uid' => 900, 'target' => 'https://listener.example/', 'target_statuscode' => 302, 'force_https' => 0, 'disable_hitcount' => 1, 'keep_query_parameters' => 1];
        if ($event->getPath() === '/listener/match') {
            $event->setMatchedRedirect(['target' => 'https://' . $event->getDomain() . '.example/' . $event->getMatchDomainName() . $event->getPath() . '?' . $event->getQuery()] + $redirect);
        }
        if ($event->getPath() === '/listener/any host' && $event->getMatchDomainName() === '*') {
            $event->setMatchedRedirect($redirect);
        }
        if ($event->getPath() === '/listener/empty') {
            $event->setMatchedRedirect([]);
        }
    }

    #[AsEventListener('rust-oracle-redirects-hit')]
    public function hit(RedirectWasHitEvent $event): void
    {
        $path = $event->getRequest()->getUri()->getPath();
        if ($path === '/listener/response') {
            $event->setResponse(
                $event->getResponse()
                    ->withStatus(308)
                    ->withHeader('X-Listener', $event->getMatchedRedirect()['source_path'] . ' to ' . $event->getTargetUrl())
            );
        }
    }

    /** For the parameter "listener", so that the other requests show the module alone. */
    #[AsEventListener('rust-oracle-redirects-module')]
    public function module(ModifyRedirectManagementControllerViewDataEvent $event): void
    {
        if (!isset($event->getRequest()->getQueryParams()['listener'])) {
            return;
        }
        $event->setRedirects(array_slice($event->getRedirects(), 0, 1));
        $event->setHosts([['name' => 'listener.example']]);
        $event->setStatusCodes([['code' => 399]]);
        $event->setCreationTypes([7 => 'By a <listener>']);
        $event->setIntegrityStatusCodes(['listened' => 'Listened']);
        $event->setCreators($event->getCreators() + [77 => ['label' => 'Listener', 'avatar' => '', 'filterValue' => 77]]);
        $event->setShowHitCounter(!$event->getShowHitCounter());
    }

    /** For the paths of `CommandsOracleTest`. */
    #[AsEventListener('rust-oracle-redirects-integrity')]
    public function integrity(RedirectIntegrityCheckEvent $event): void
    {
        $event->setIntegrityStatus(match ($event->getSourcePath()) {
            '/listener/status' => 'found_by_listener',
            '/listener/known' => 'shadowed',
            '/listener/none' => 'no_conflict',
            default => null,
        });
    }
}
