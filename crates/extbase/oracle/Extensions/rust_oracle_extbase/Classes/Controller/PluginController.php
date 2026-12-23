<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleExtbase\Controller;

use Psr\Http\Message\ResponseInterface;
use TYPO3\CMS\Core\Pagination\ArrayPaginator;
use TYPO3\CMS\Core\Pagination\SimplePagination;
use TYPO3\CMS\Core\Pagination\SlidingWindowPagination;
use TYPO3\CMS\Core\Type\ContextualFeedbackSeverity;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Extbase\Configuration\ConfigurationManagerInterface;
use TYPO3\CMS\Extbase\Http\ForwardResponse;
use TYPO3\CMS\Extbase\Mvc\Controller\ActionController;
use TYPO3\CMS\Extbase\Pagination\QueryResultPaginator;
use TYPO3Tests\BlogExample\Domain\Repository\BlogRepository;

/**
 * Actions without parameters: they show what the framework makes of a request, without the
 * property mapper. `typedAction` is the exception.
 */
class PluginController extends ActionController
{
    protected function initializeAction(): void
    {
        $this->settings['initialized'] = $this->actionMethodName;
    }

    public function listAction(): ResponseInterface
    {
        $this->view->assign('items', ['first' => 'One', 'second' => 'Two & <b>three</b>']);
        return $this->htmlResponse();
    }

    public function infoAction(): ResponseInterface
    {
        return $this->htmlResponse($this->info());
    }

    public function uncachedAction(): ResponseInterface
    {
        return $this->htmlResponse('<p>uncached at ' . $GLOBALS['EXEC_TIME'] . '</p>');
    }

    public function forwardAction(): ResponseInterface
    {
        $response = new ForwardResponse($this->raw('to', 'info'));
        if ($this->request->hasArgument('controllerName')) {
            $response = $response->withControllerName($this->raw('controllerName'));
        }
        if ($this->request->hasArgument('extensionName')) {
            $response = $response->withExtensionName($this->raw('extensionName'));
        }
        if ($this->request->hasArgument('keep')) {
            return $response;
        }
        return $response->withArguments(['forwarded' => 'yes', 'list' => [1, 'two' => null], '@action' => 'dropped']);
    }

    public function loopAction(): ResponseInterface
    {
        return new ForwardResponse('loop');
    }

    public function redirectAction(): ResponseInterface
    {
        $pageUid = $this->raw('pageUid');
        return $this->redirect(
            $this->raw('to', 'info'),
            $this->raw('controllerName') ?: null,
            $this->raw('extensionName') ?: null,
            $this->request->hasArgument('with') ? (array)$this->request->getArgument('with') : null,
            $pageUid !== '' ? (int)$pageUid : null,
            null,
            (int)$this->raw('statusCode', '303'),
        );
    }

    public function redirectUriAction(): ResponseInterface
    {
        return $this->redirectToUri($this->raw('uri'));
    }

    public function statusAction(): ResponseInterface
    {
        if ($this->request->hasArgument('content')) {
            $this->throwStatus(410, 'Gone', $this->raw('content'));
        }
        $this->throwStatus(503, 'Busy');
    }

    public function headerAction(): ResponseInterface
    {
        return $this->htmlResponse('<p>with headers</p>')
            ->withHeader('X-Plugin', 'one')
            ->withAddedHeader('X-Plugin', 'two')
            ->withHeader('Cache-Control', 'plugin');
    }

    public function failedAction(): ResponseInterface
    {
        return $this->htmlResponse('<p>failed at ' . $GLOBALS['EXEC_TIME'] . '</p>')
            ->withStatus((int)$this->raw('statusCode', '404'));
    }

    public function jsonAction(): ResponseInterface
    {
        return $this->jsonResponse('{"json":true}');
    }

    public function flashAction(): ResponseInterface
    {
        $this->addFlashMessage('Kept for "later"', 'Session');
        $this->addFlashMessage('Shown now', '', ContextualFeedbackSeverity::WARNING, false);
        if ($this->request->hasArgument('to')) {
            return $this->redirect($this->raw('to'));
        }
        return $this->htmlResponse('<p>flash</p>');
    }

    public function messagesAction(): ResponseInterface
    {
        if ($this->request->hasArgument('add')) {
            $this->addFlashMessage($this->raw('add'), 'Added', ContextualFeedbackSeverity::ERROR, false);
        }
        return $this->htmlResponse();
    }

    public function translateAction(): ResponseInterface
    {
        return $this->htmlResponse();
    }

    public function pagesAction(): ResponseInterface
    {
        $paginator = new ArrayPaginator(range(1, 23), (int)$this->raw('page', '1'), (int)$this->raw('size', '5'));
        $this->view->assignMultiple([
            'paginator' => $paginator,
            'simple' => new SimplePagination($paginator),
            'sliding' => new SlidingWindowPagination($paginator, (int)$this->raw('links', '3')),
        ]);
        return $this->htmlResponse();
    }

    public function blogsAction(): ResponseInterface
    {
        $query = GeneralUtility::makeInstance(BlogRepository::class)->createQuery();
        $query->getQuerySettings()->setRespectStoragePage(false);
        $query->setOrderings(['uid' => 'ASC']);
        $paginator = new QueryResultPaginator($query->execute(), (int)$this->raw('page', '1'), (int)$this->raw('size', '2'));
        $this->view->assignMultiple([
            'paginator' => $paginator,
            'simple' => new SimplePagination($paginator),
            'sliding' => new SlidingWindowPagination($paginator, (int)$this->raw('links', '3')),
        ]);
        return $this->htmlResponse();
    }

    public function formAction(): ResponseInterface
    {
        return $this->htmlResponse();
    }

    public function fieldsAction(): ResponseInterface
    {
        $this->view->assign('options', ['a' => 'Option A', 'b' => 'Option <B>', 3 => 'Three']);
        return $this->htmlResponse();
    }

    public function layoutAction(): ResponseInterface
    {
        return $this->htmlResponse();
    }

    public function withoutTemplateAction(): ResponseInterface
    {
        return $this->htmlResponse();
    }

    public function assetsAction(): ResponseInterface
    {
        return $this->htmlResponse();
    }

    public function urisAction(): ResponseInterface
    {
        $uris = [];
        $build = function (string $name, \Closure $configure) use (&$uris): void {
            $this->uriBuilder->reset();
            try {
                $uris[$name] = $configure($this->uriBuilder);
            } catch (\Exception $exception) {
                $uris[$name] = $exception->getCode();
            }
        };
        $build('plain', static fn($b) => $b->uriFor());
        $build('action', static fn($b) => $b->uriFor('list'));
        $build('arguments', static fn($b) => $b->uriFor('info', ['a' => 1, 'b' => ['c' => 'ä & ö', 'd' => null]]));
        $build('other controller', static fn($b) => $b->uriFor('index', [], 'Other'));
        $build('other plugin by action', static fn($b) => $b->uriFor('second', [], 'Other'));
        $build('ambiguous plugin', static fn($b) => $b->uriFor('info', [], 'Other', 'RustOracleExtbase'));
        $build('unknown action', static fn($b) => $b->uriFor('unknown'));
        $build('plugin name', static fn($b) => $b->uriFor('second', [], 'Other', null, 'Second'));
        $build('other extension', static fn($b) => $b->uriFor('list', [], 'Blog', 'BlogExample'));
        $build('unknown extension', static fn($b) => $b->uriFor('list', [], 'Blog', 'Nowhere', 'Any'));
        $build('page', static fn($b) => $b->setTargetPageUid(2)->uriFor('list'));
        $build('restricted page', static fn($b) => $b->setTargetPageUid(3)->uriFor('list'));
        $build('linked restricted page', static fn($b) => $b->setTargetPageUid(3)->setLinkAccessRestrictedPages(true)->uriFor('list'));
        $build('missing page', static fn($b) => $b->setTargetPageUid(4711)->uriFor('list'));
        $build('page type', static fn($b) => $b->setTargetPageType(98)->uriFor('list'));
        $build('format', static fn($b) => $b->setFormat('xml')->uriFor('list'));
        $build('mapped format', static fn($b) => $b->setFormat('txt')->uriFor('list'));
        $build('section', static fn($b) => $b->setSection('top')->uriFor('list'));
        $build('absolute', static fn($b) => $b->setCreateAbsoluteUri(true)->uriFor('list'));
        $build('absolute scheme', static fn($b) => $b->setCreateAbsoluteUri(true)->setAbsoluteUriScheme('https')->uriFor('list'));
        $build('language', static fn($b) => $b->setLanguage('1')->uriFor('list'));
        $build('no cache', static fn($b) => $b->setNoCache(true)->uriFor('list'));
        $build('prefix', static fn($b) => $b->setArgumentPrefix('my')->uriFor('list', ['a' => 1]));
        $build('additional', static fn($b) => $b->setArguments(['foo' => ['bar' => 'baz'], 'tx_rustoracleextbase_main' => ['a' => 0, 'b' => 2]])->uriFor('info', ['a' => 1]));
        $build('query string', static fn($b) => $b->setAddQueryString(true)->uriFor('list'));
        $build('untrusted query string', static fn($b) => $b->setAddQueryString('untrusted')->uriFor('list'));
        $build('excluded query string', static fn($b) => $b->setAddQueryString('untrusted')->setArgumentsToBeExcludedFromQueryString(['tx_rustoracleextbase_main[keep]', 'cHash'])->uriFor('list'));
        $build('page without plugin', static fn($b) => $b->setTargetPageUid(2)->setArguments(['x' => 'y'])->build());
        return $this->htmlResponse($this->json($uris));
    }

    public function typedAction(string $title, int $number = 5, bool $flag = false, ?array $list = null): ResponseInterface
    {
        return $this->htmlResponse($this->json([$title, $number, $flag, $list]));
    }

    public function exceptionAction(): ResponseInterface
    {
        throw new \DomainException('Failure of the plugin', 1766500000);
    }

    private function raw(string $name, string $default = ''): string
    {
        return $this->request->hasArgument($name) ? (string)$this->request->getArgument($name) : $default;
    }

    private function info(): string
    {
        $framework = $this->configurationManager->getConfiguration(ConfigurationManagerInterface::CONFIGURATION_TYPE_FRAMEWORK);
        unset($framework['controllerConfiguration']);
        return $this->json([
            'extension' => $this->request->getControllerExtensionName(),
            'plugin' => $this->request->getPluginName(),
            'controller' => $this->request->getControllerName(),
            'class' => $this->request->getControllerObjectName(),
            'action' => $this->request->getControllerActionName(),
            'format' => $this->request->getFormat(),
            'arguments' => $this->request->getArguments(),
            'original' => $this->request->getAttribute('extbase')->getOriginalRequest()?->getControllerActionName(),
            'settings' => $this->settings,
            'framework' => $framework,
        ]);
    }

    private function json(mixed $value): string
    {
        return '<pre>' . htmlspecialchars(json_encode($value, JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE)) . '</pre>';
    }
}
