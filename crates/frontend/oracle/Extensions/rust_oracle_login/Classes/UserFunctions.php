<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleLogin;

use Psr\Http\Message\ServerRequestInterface;
use TYPO3\CMS\Core\Attribute\AsAllowedCallable;
use TYPO3\CMS\Core\Context\Context;
use TYPO3\CMS\Core\Context\SecurityAspect;
use TYPO3\CMS\Core\Security\RequestToken;

/**
 * User functions of the login and page cache oracle; `tests/frontend_login.rs` registers the
 * same functions in Rust.
 */
final readonly class UserFunctions
{
    public function __construct(private Context $context) {}

    /**
     * The hidden field of a login form; the configuration sets scope and params of the token.
     */
    #[AsAllowedCallable]
    public function requestToken(string $content, array $configuration): string
    {
        $token = RequestToken::create($configuration['scope'] ?? 'core/user-auth/fe');
        if (isset($configuration['pid'])) {
            $token = $token->withMergedParams(['pid' => $configuration['pid']]);
        }
        $nonce = SecurityAspect::provideIn($this->context)->provideNonce();
        return '<input type="hidden" name="__RequestToken" value="' . $token->toHashSignedJwt($nonce) . '">';
    }

    /**
     * Writes the posted session values and prints the current ones.
     */
    #[AsAllowedCallable]
    public function session(string $content, array $configuration, ServerRequestInterface $request): string
    {
        $user = $request->getAttribute('frontend.user');
        foreach (['ses', 'user'] as $type) {
            foreach ((array)($request->getParsedBody()[$type] ?? []) as $key => $value) {
                $user->setKey($type, $key, $value === '' ? null : $value);
            }
        }
        return '<code>' . json_encode([$user->getKey('ses', 'oracle'), $user->getKey('user', 'oracle')]) . '</code>';
    }

    #[AsAllowedCallable]
    public function fail(): string
    {
        throw new \RuntimeException('Oracle failure', 1766400000);
    }
}
