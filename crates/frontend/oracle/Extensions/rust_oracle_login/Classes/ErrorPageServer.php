<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleLogin;

use GuzzleHttp\Exception\ConnectException;
use GuzzleHttp\Promise\Create;
use GuzzleHttp\Promise\PromiseInterface;
use GuzzleHttp\Psr7\Response;
use Psr\Http\Message\RequestInterface;

/**
 * Another server with error pages, in place of the network.
 */
final readonly class ErrorPageServer
{
    public static function create(callable $handler): \Closure
    {
        return static function (RequestInterface $request): PromiseInterface {
            $html = ['Content-Type' => 'text/html; charset=utf-8', 'X-Other' => 'other', 'Set-Cookie' => 'other=1'];
            $path = $request->getUri()->getPath();
            return match (true) {
                $path === '/ok' => Create::promiseFor(new Response(200, $html, '<p>Error page of another server</p>')),
                $path === '/plain' => Create::promiseFor(new Response(200, ['Content-Type' => 'text/plain'], 'Plain')),
                $path === '/untyped' => Create::promiseFor(new Response(200, [], 'Untyped')),
                $path === '/empty' => Create::promiseFor(new Response(204, $html)),
                $path === '/headers' => Create::promiseFor(new Response(200, $html, json_encode([
                    'method' => $request->getMethod(),
                    'uri' => (string)$request->getUri(),
                    'Content-Type' => $request->getHeader('Content-Type'),
                    'Requested-By' => $request->getHeader('Requested-By'),
                    'User-Agent' => $request->getHeader('User-Agent'),
                    'Cookie' => $request->getHeader('Cookie'),
                ], JSON_THROW_ON_ERROR))),
                $path === '/moved' => Create::promiseFor(new Response(301, ['Location' => '/ok'])),
                $path === '/circle' => Create::promiseFor(new Response(302, ['Location' => '/circle'])),
                $path === '/refused' => Create::rejectionFor(new ConnectException('Connection refused', $request)),
                $path === '/broken' => Create::promiseFor(new Response(500, $html, 'Broken')),
                default => Create::promiseFor(new Response(404, $html, 'Missing')),
            };
        };
    }
}
