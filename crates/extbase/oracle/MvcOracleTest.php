<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Extbase;

use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Pagination\ArrayPaginator;
use TYPO3\CMS\Core\Pagination\SimplePagination;
use TYPO3\CMS\Core\Pagination\SlidingWindowPagination;
use TYPO3\CMS\Extbase\Mvc\View\JsonView;
use TYPO3\CMS\Extbase\Utility\ExtensionUtility;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;
use TYPO3Tests\BlogExample\Domain\Model\Blog;
use TYPO3Tests\BlogExample\Domain\Model\DateExample;
use TYPO3Tests\BlogExample\Domain\Model\Post;

/**
 * Records what the requests of FrontendExtbaseOracleTest and BackendExtbaseOracleTest do not
 * reach: the configurations of JsonView, paginations of all sizes and controller aliases.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/extbase/oracle/MvcOracleTest.php
 */
final class MvcOracleTest extends FunctionalTestCase
{
    protected bool $initializeDatabase = false;

    protected array $testExtensionsToLoad = [
        'typo3/sysext/extbase/Tests/Functional/Fixtures/Extensions/blog_example',
    ];

    private function blog(): Blog
    {
        $blog = new Blog();
        $blog->setTitle('A "blog"');
        $blog->setDescription('Größe');
        foreach (['One', 'Two'] as $title) {
            $post = new Post();
            $post->setTitle($title);
            $post->setBlog($blog);
            $blog->addPost($post);
        }
        return $blog;
    }

    private function dates(): DateExample
    {
        $dates = new DateExample();
        $dates->setDatetimeText(new \DateTime('2013-08-15T15:25:30', new \DateTimeZone('America/Los_Angeles')));
        return $dates;
    }

    private static function jsonCases(): array
    {
        $deep = ['foo' => 'bar', 1 => 'baz', 'deep' => ['test' => 'value', 'more' => ['a' => 1, 'b' => null]]];
        $people = [['name' => 'A', 'secret' => 'x'], ['name' => 'B', 'secret' => 'y']];
        $only = static fn(string ...$names): array => ['_only' => $names];
        return [
            [['value' => 'Foo'], null, []],
            [['value' => "Gürkchen / \"quoted\" \\ <b>\n\u{2028}"], null, []],
            [['value' => 1.0, 'other' => 2], null, []],
            [['foo' => 'Foo'], null, []],
            [['foo' => 'Foo'], ['foo'], []],
            [['foo' => 'Foo', 'bar' => true], ['foo', 'bar'], []],
            [['foo' => 'Foo', 'bar' => null], ['bar', 'foo', 'missing'], []],
            [['foo' => 'Foo'], [], []],
            [['value' => []], null, []],
            [['value' => ['a', 'b']], null, []],
            [['value' => [1 => 'a', 2 => 'b']], null, []],
            [['value' => $deep], null, []],
            [['value' => $deep], null, ['value' => $only('foo')]],
            [['value' => $deep], null, ['value' => $only('deep')]],
            [['value' => $deep], null, ['value' => $only('foo') + ['_exclude' => ['foo']]]],
            [['value' => $deep], null, ['value' => ['_only' => [1]]]],
            [['value' => $deep], null, ['value' => ['_only' => ['1']]]],
            [['value' => $deep], null, ['value' => ['_only' => 'foo']]],
            [['value' => $deep], null, ['value' => ['_only' => []]]],
            [['value' => $deep], null, ['value' => ['_exclude' => ['deep', '1']]]],
            [['value' => $deep], null, ['value' => ['deep' => ['_exclude' => ['more']]]]],
            [['value' => $deep], null, ['value' => ['_descend' => ['deep' => $only('test')]]]],
            [['value' => $deep], null, ['_exclude' => ['foo']]],
            [['value' => $people], null, ['value' => ['_descendAll' => ['_exclude' => ['secret']]]]],
            [['value' => $people], null, ['value' => [1 => $only('name')]]],
            [['value' => $people], null, ['value' => ['_descendAll' => 'secret', '_exclude' => [0]]]],
            [['people' => $people, 'value' => $deep], ['people', 'value'], ['people' => ['_descendAll' => $only('name')], 'value' => $only('foo')]],
            [['people' => $people, 'value' => $deep], ['people', 'value'], ['_exclude' => ['people']]],
            [['people' => $people, 'value' => $deep], ['people'], ['people' => ['_descendAll' => $only('name')]]],
            [['value' => '$blog'], null, []],
            [['value' => ['$blog']], null, []],
            [['value' => '$blog'], null, ['value' => $only('title', 'posts')]],
            [['value' => '$blog'], null, ['value' => ['_exclude' => ['title', 'pid']]]],
            [['value' => '$blog'], null, ['value' => $only('title', 'posts') + ['_descend' => ['posts' => []]]]],
            [['value' => '$blog'], null, ['value' => $only('title', 'posts') + ['_descend' => ['posts' => ['_descendAll' => $only('title')]]]]],
            [['value' => '$blog'], null, ['value' => $only('title', 'posts', 'blog') + ['_recursive' => ['posts']]]],
            [['value' => '$blog'], null, ['value' => $only('title') + ['_exposeClassName' => 1]]],
            [['value' => '$blog'], null, ['value' => $only('title') + ['_exposeClassName' => 2]]],
            [['value' => '$blog'], null, ['value' => $only('title') + ['_exposeClassName' => 3]]],
            [['value' => '$dates'], null, ['value' => ['_descend' => ['datetimeText' => []]]]],
        ];
    }

    private function resolve(mixed $value): mixed
    {
        return match (true) {
            is_array($value) => array_map($this->resolve(...), $value),
            $value === '$blog' => $this->blog(),
            $value === '$dates' => $this->dates(),
            default => $value,
        };
    }

    #[Test]
    public function record(): void
    {
        $json = [];
        foreach (self::jsonCases() as [$variables, $toRender, $configuration]) {
            $view = new JsonView();
            $view->assignMultiple($this->resolve($variables));
            if ($toRender !== null) {
                $view->setVariablesToRender($toRender);
            }
            $view->setConfiguration($configuration);
            $json[] = ['variables' => $variables, 'toRender' => $toRender, 'configuration' => $configuration, 'json' => $view->render()];
        }

        $pagination = [];
        foreach ([0, 1, 4, 5, 6, 23] as $items) {
            foreach ([1, 5, 30] as $size) {
                foreach ([1, 2, 3, 12, 100] as $page) {
                    foreach ([0, 1, 2, 3, 4, 5, 20] as $links) {
                        $paginator = new ArrayPaginator($items > 0 ? range(1, $items) : [], $page, $size);
                        $simple = new SimplePagination($paginator);
                        $sliding = new SlidingWindowPagination($paginator, $links);
                        $pagination[] = [
                            'input' => [$items, $size, $page, $links],
                            'paginator' => [
                                $paginator->getPaginatedItems(),
                                $paginator->getCurrentPageNumber(),
                                $paginator->getNumberOfPages(),
                                $paginator->getKeyOfFirstPaginatedItem(),
                                $paginator->getKeyOfLastPaginatedItem(),
                            ],
                            'simple' => self::numbers($simple),
                            'sliding' => [
                                ...self::numbers($sliding),
                                $sliding->getDisplayRangeStart(),
                                $sliding->getDisplayRangeEnd(),
                                $sliding->getHasLessPages(),
                                $sliding->getHasMorePages(),
                                $sliding->getMaximumNumberOfLinks(),
                            ],
                        ];
                    }
                }
            }
        }

        $aliases = [];
        foreach ([
            'Vendor\\Ext\\Controller\\BlogController',
            'Vendor\\Ext\\Controller\\Backend\\BlogController',
            'Vendor\\Ext\\Controller\\Controller\\Admin\\BlogController',
            'Vendor\\Ext\\BlogController',
            'Vendor\\MyController\\Admin\\BlogController',
            'BlogController',
            'Controller',
            'Vendor\\Ext\\Controller\\Blog',
            'Vendor\\Ext\\Controller\\Blogcontroller',
        ] as $class) {
            $aliases[$class] = ExtensionUtility::resolveControllerAliasFromControllerClassName($class);
        }

        file_put_contents(
            __DIR__ . '/../tests/fixtures/mvc.json',
            json_encode(
                ['json' => $json, 'pagination' => $pagination, 'aliases' => $aliases],
                JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION
            ) . "\n"
        );
        self::assertNotEmpty($json);
    }

    private static function numbers(SimplePagination|SlidingWindowPagination $pagination): array
    {
        return [
            $pagination->getPreviousPageNumber(),
            $pagination->getNextPageNumber(),
            $pagination->getFirstPageNumber(),
            $pagination->getLastPageNumber(),
            $pagination->getStartRecordNumber(),
            $pagination->getEndRecordNumber(),
            $pagination->getAllPageNumbers(),
        ];
    }
}
