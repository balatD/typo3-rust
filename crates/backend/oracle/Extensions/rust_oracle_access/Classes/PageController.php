<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleAccess;

use Psr\Http\Message\ResponseInterface;
use Psr\Http\Message\ServerRequestInterface;
use Symfony\Component\DependencyInjection\Attribute\Autoconfigure;
use TYPO3\CMS\Backend\Routing\Router;
use TYPO3\CMS\Backend\Routing\UriBuilder;
use TYPO3\CMS\Backend\Template\ModuleTemplateFactory;
use TYPO3\CMS\Core\Http\JsonResponse;

#[Autoconfigure(public: true)]
final readonly class PageController
{
    public function __construct(
        private ModuleTemplateFactory $moduleTemplateFactory,
        private UriBuilder $uriBuilder,
    ) {}

    /** A page with links to all routes */
    public function listAction(ServerRequestInterface $request): ResponseInterface
    {
        $links = [];
        foreach ([
            ['access_list', []],
            ['access_other_name', ['id' => 1]],
            ['access_module', []],
            ['access_module_alias', []],
            ['access_module.detail', ['item' => 5, 'id' => 1]],
            ['access_detail', ['item' => 1, 'view' => 'short']],
            ['access_detail', ['item' => 2]],
            ['access_detail', ['item' => 'text']],
            ['access_detail', []],
            ['access_file', ['name' => 'a.b', 'format' => 'txt', 'x' => ['y' => 'ä/&']]],
            ['access_file', ['name' => '..', 'format' => 'txt']],
            ['access_post', []],
            ['access_invoke', []],
            ['access_public', []],
            ['access_no_login', []],
            ['access_admin_module', []],
            ['access_user_module', []],
            ['access_unknown_module', []],
            ['access_sudo', []],
            ['access_referrer', []],
            ['access_refresh', []],
            ['access_error', []],
            ['access_admin', []],
            ['ajax_access_info', []],
            ['ajax_access_post', []],
            ['ajax_access_admin_module', []],
            ['access_unknown', []],
        ] as [$route, $parameters]) {
            try {
                $links[] = $route . ': ' . $this->uriBuilder->buildUriFromRoute($route, $parameters);
            } catch (\Exception $exception) {
                $links[] = $route . ': ' . $exception::class . ': ' . $exception->getMessage();
            }
        }
        $moduleTemplate = $this->moduleTemplateFactory->create($request);
        $moduleTemplate->setTitle('Access', 'List');
        $moduleTemplate->assignMultiple(['links' => $links, 'user' => $GLOBALS['BE_USER']->user['username']]);
        return $moduleTemplate->renderResponse('Access/List');
    }

    public function infoAction(ServerRequestInterface $request): ResponseInterface
    {
        $query = $request->getQueryParams();
        unset($query['token']);
        return new JsonResponse([
            'route' => $request->getAttribute('route')->getOption('_identifier'),
            'arguments' => $request->getAttribute('routing')->getArguments(),
            'module' => $request->getAttribute('module')?->getIdentifier(),
            'method' => $request->getMethod(),
            'query' => $query,
            'body' => $request->getParsedBody(),
            'header' => $request->getHeaderLine('X-Oracle'),
            'user' => $GLOBALS['BE_USER']->user['username'] ?? null,
        ]);
    }

    public function errorAction(): ResponseInterface
    {
        throw new \RuntimeException('The target failed', 1733400000);
    }
}
