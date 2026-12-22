<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustDemo;

use Symfony\Component\DependencyInjection\Attribute\Autoconfigure;
use TYPO3\CMS\Core\Attribute\AsAllowedCallable;
use TYPO3\CMS\Core\Context\Context;
use TYPO3\CMS\Core\Context\SecurityAspect;
use TYPO3\CMS\Core\Security\RequestToken;

/**
 * The request token of the plain HTML login form; `crates/server/src/demo.rs` does the same in
 * the Rust server.
 */
#[Autoconfigure(public: true)]
final readonly class LoginForm
{
    public function __construct(private Context $context) {}

    #[AsAllowedCallable]
    public function requestToken(): string
    {
        $nonce = SecurityAspect::provideIn($this->context)->provideNonce();
        return RequestToken::create('core/user-auth/fe')->toHashSignedJwt($nonce);
    }
}
