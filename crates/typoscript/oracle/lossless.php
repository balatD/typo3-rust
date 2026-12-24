<?php

declare(strict_types=1);

/*
 * Runs the sources of tests/fixtures/oracle.json and lossless-cases.php through the upstream
 * LosslessTokenizer and CommentAwareAstBuilder and records the tokens and the tree with
 * comments, previous and original values and identifiers. Repository files are recorded as
 * hashes only.
 *
 * Usage: Build/Scripts/rustOracle.sh typoscript lossless
 */

use Psr\EventDispatcher\EventDispatcherInterface;
use TYPO3\CMS\Core\TypoScript\AST\CommentAwareAstBuilder;
use TYPO3\CMS\Core\TypoScript\AST\Node\NodeInterface;
use TYPO3\CMS\Core\TypoScript\AST\Node\ReferenceChildNode;
use TYPO3\CMS\Core\TypoScript\AST\Node\RootNode;
use TYPO3\CMS\Core\TypoScript\AST\Traverser\AstTraverser;
use TYPO3\CMS\Core\TypoScript\AST\Visitor\AstSortChildrenVisitor;
use TYPO3\CMS\Core\TypoScript\Tokenizer\LosslessTokenizer;

$root = dirname(__DIR__, 3);
require $root . '/vendor/autoload.php';

$cases = [];
foreach (json_decode(file_get_contents(__DIR__ . '/../tests/fixtures/oracle.json'), true, 512, JSON_THROW_ON_ERROR) as $case) {
    $cases[] = ['name' => $case['name'], 'source' => $case['source'], 'constants' => $case['constants']];
}
foreach (require __DIR__ . '/lossless-cases.php' as $name => $case) {
    $cases[] = ['name' => 'lossless ' . $name, 'source' => $case[0], 'constants' => $case[1] ?? []];
}

$eventDispatcher = new class () implements EventDispatcherInterface {
    public function dispatch(object $event): object
    {
        return $event;
    }
};

$dump = static function (NodeInterface $node) use (&$dump): array {
    $children = [];
    foreach ($node->getNextChild() as $child) {
        $children[] = $dump($child);
    }
    return [
        $node->getIdentifier(),
        (string)$node->getName(),
        $node->getValue(),
        $node->getPreviousValue(),
        $node->getOriginalValueTokenStream() === null ? null : (string)$node->getOriginalValueTokenStream(),
        $node instanceof ReferenceChildNode ? (string)$node->getReferenceSourceStream() : null,
        array_map(strval(...), $node->getComments()),
        $children,
    ];
};

$flags = JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR;
$out = [];
foreach ($cases as $case) {
    $result = [];
    try {
        $lines = [];
        $lineStream = (new LosslessTokenizer())->tokenize($case['source']);
        foreach ($lineStream->getNextLine() as $line) {
            $tokens = [];
            foreach ($line->getTokenStream()->getAll() as $token) {
                $tokens[] = [$token->getType()->value, $token->getValue(), $token->getLine(), $token->getColumn()];
            }
            $lines[] = [substr((new ReflectionClass($line))->getShortName(), 0, -4), $tokens];
        }
        $result['lines'] = $lines;
        $result['source'] = (string)$lineStream;
        $ast = (new CommentAwareAstBuilder($eventDispatcher))->build($lineStream, new RootNode(), $case['constants']);
        $ast->setIdentifier('oracle');
        $result['ast'] = $dump($ast);
        (new AstTraverser())->traverse($ast, [new AstSortChildrenVisitor()]);
        $result['sorted'] = $dump($ast);
        foreach ($ast->flatten() as $name => $value) {
            $result['flat'][] = [(string)$name, $value];
        }
    } catch (Throwable $e) {
        $result = ['error' => $e->getCode()];
    }
    $case['constants'] = (object)$case['constants'];
    if (str_starts_with($case['name'], 'typo3/sysext/')) {
        $case['hash'] = sha1(json_encode($result, $flags));
        unset($case['source']);
    } else {
        $case['result'] = $result;
    }
    $out[] = $case;
}
file_put_contents($argv[1], json_encode($out, $flags) . "\n");
fwrite(STDERR, count($out) . " cases written\n");
