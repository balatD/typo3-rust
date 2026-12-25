<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleAccess;

use Psr\Http\Message\ResponseInterface;
use Symfony\Component\DependencyInjection\Attribute\Autoconfigure;
use TYPO3\CMS\Core\Http\HtmlResponse;

#[Autoconfigure(public: true)]
final class InvokableTarget
{
    public function __invoke(): ResponseInterface
    {
        return new HtmlResponse('invoked', 202, ['X-Oracle' => 'invoked']);
    }
}
