<?php

declare(strict_types=1);

namespace TYPO3\RustConverter;

use PhpParser\Node;
use PhpParser\Node\Arg;
use PhpParser\Node\Expr;
use PhpParser\Node\Name;
use PhpParser\Node\Scalar;
use PhpParser\Node\Stmt;
use PhpParser\NodeTraverser;
use PhpParser\NodeVisitor\NameResolver;
use PhpParser\ParserFactory;
use TYPO3\CMS\Core\Configuration\ExtensionConfiguration;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Schema\Struct\SelectItem;
use TYPO3\CMS\Core\Utility\ExtensionManagementUtility;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Extbase\Utility\ExtensionUtility;

/**
 * Something in a PHP file that has no counterpart in YAML.
 */
final class Unsupported extends \RuntimeException
{
    public function __construct(public readonly Node $node, public readonly string $reason)
    {
        parent::__construct($reason);
    }
}

/**
 * A value that is only known when the configuration is loaded: `$get`, `$if` or `$unfinished`.
 */
final class Dynamic
{
    /**
     * @param ?array $condition The condition this is the result of
     */
    public function __construct(public readonly array $yaml, public readonly ?array $condition = null) {}
}

/**
 * What a file is, and what its operations and references start in.
 */
enum Kind
{
    /** Returns data that is used as it is */
    case Data;
    /** Returns a table, which may refer to other values */
    case Table;
    case TcaOverrides;
    case SiteOverrides;
    case Localconf;

    public function hasOperations(): bool
    {
        return $this !== self::Data && $this !== self::Table;
    }

    /** The key of $GLOBALS the operations change */
    public function root(): ?string
    {
        return match ($this) {
            self::TcaOverrides => 'TCA',
            self::SiteOverrides => 'SiteConfiguration',
            self::Localconf => 'TYPO3_CONF_VARS',
            default => null,
        };
    }

    /** The reference for a key of $GLOBALS */
    public function reference(mixed $global): ?string
    {
        return match (true) {
            $this === self::Data => null,
            $global === 'TYPO3_CONF_VARS' => 'conf',
            $global === $this->root() => 'tca',
            default => null,
        };
    }
}

/**
 * Translates one file without executing it. Only constants, enum cases and a few functions of PHP
 * without side effects are evaluated.
 */
final class Translator
{
    private const METHODS = [
        ExtensionManagementUtility::class => [
            'addTCAcolumns' => 'TCA', 'addToAllTCAtypes' => 'TCA', 'addFieldsToPalette' => 'TCA', 'addTcaSelectItem' => 'TCA',
            'addTcaSelectItemGroup' => 'TCA', 'addRecordType' => 'TCA', 'addUserSetting' => 'TCA', 'addStaticFile' => 'TCA',
            'addPlugin' => 'TCA', 'registerPageTSConfigFile' => 'TCA', 'addTypoScript' => 'TYPO3_CONF_VARS',
            'addTypoScriptSetup' => 'TYPO3_CONF_VARS', 'addTypoScriptConstants' => 'TYPO3_CONF_VARS', 'addService' => 'TYPO3_CONF_VARS',
        ],
        ExtensionUtility::class => ['registerPlugin' => 'TCA', 'configurePlugin' => 'TYPO3_CONF_VARS'],
    ];

    /** Functions whose result depends on nothing but their arguments */
    private const FUNCTIONS = [
        'trim', 'ltrim', 'rtrim', 'implode', 'explode', 'sprintf', 'str_replace', 'str_repeat', 'strtolower', 'strtoupper', 'ucfirst', 'lcfirst',
        'substr', 'array_merge', 'array_merge_recursive', 'array_replace', 'array_replace_recursive', 'array_keys', 'array_values', 'array_fill_keys',
        'array_combine', 'array_flip', 'array_unique', 'range', 'count',
    ];

    /** @var list<array{line: int, reason: string, source: string}> */
    public array $unfinished = [];

    /** @var array<string, mixed> Local variables: data, Dynamic or an Expr\Closure */
    private array $variables = [];

    /** @var array<string, int> How many operations there were when a variable was set */
    private array $setAfter = [];

    /** @var list<?array> What the operations so far changed: a path, or null for anything */
    private array $writes = [];

    private string $source = '';

    public function __construct(private readonly Kind $kind) {}

    /**
     * The value or the list of operations of a file, as it is written to YAML.
     */
    public function translate(string $source): mixed
    {
        $this->source = $source;
        $traverser = new NodeTraverser(new NameResolver());
        $statements = $traverser->traverse((new ParserFactory())->createForNewestSupportedVersion()->parse($source) ?? []);
        if ($this->kind->hasOperations()) {
            return $this->toYaml($this->statements($statements, true));
        }
        foreach ($statements as $statement) {
            if ($statement instanceof Stmt\Return_ && $statement->expr !== null) {
                $unfinished = $this->unfinished;
                $result = $this->part($statement->expr, fn(): mixed => $this->value($statement->expr));
                // Without the statements before, the value may be wrong
                return $unfinished === [] ? $this->toYaml($result) : ['$unfinished' => $unfinished];
            }
            if ($this->statements([$statement]) !== [] && $this->unfinished === []) {
                $this->unfinished($statement, 'a file that returns data cannot have operations');
            }
        }
        if ($this->unfinished === []) {
            $this->unfinished[] = ['line' => 1, 'reason' => 'the file returns nothing', 'source' => ''];
        }
        return ['$unfinished' => $this->unfinished];
    }

    private function toYaml(mixed $value): mixed
    {
        return match (true) {
            is_array($value) => array_map($this->toYaml(...), $value),
            $value instanceof Dynamic => $this->toYaml($value->yaml),
            $value instanceof \BackedEnum => $value->value,
            default => $value,
        };
    }

    // Reporting

    private function unfinished(Node $node, string|\Throwable $reason): Dynamic
    {
        if ($reason instanceof Unsupported) {
            $part = $reason->node === $node ? '' : trim((string)strtok($this->sourceOf($reason->node), "\n"));
            $reason = $reason->reason . ($part === '' ? '' : ': ' . $part);
        } elseif ($reason instanceof \Throwable) {
            $reason = $reason->getMessage();
        }
        $entry = ['line' => $node->getStartLine(), 'reason' => $reason, 'source' => $this->sourceOf($node)];
        $this->unfinished[] = $entry;
        return new Dynamic(['$unfinished' => $entry]);
    }

    private function sourceOf(Node $node): string
    {
        return $node->getStartFilePos() < 0 ? '' : substr($this->source, $node->getStartFilePos(), $node->getEndFilePos() - $node->getStartFilePos() + 1);
    }

    /**
     * The result of the closure, or a marker when a part has no counterpart.
     */
    private function part(Node $node, \Closure $translate): mixed
    {
        try {
            return $translate();
        } catch (\Throwable $exception) {
            return $this->unfinished($node instanceof Expr\Array_ && $exception instanceof Unsupported ? $exception->node : $node, $exception);
        }
    }

    // Statements

    /**
     * @param Stmt[] $statements
     * @param bool $isBody Whether these are the statements of a file or function, where a return ends all
     * @return list<array> Operations
     */
    private function statements(array $statements, bool $isBody = false): array
    {
        $operations = [];
        foreach (array_values($statements) as $index => $statement) {
            if ($isBody && $statement instanceof Stmt\Return_ && $this->isReturnWithoutEffect($statement)) {
                break;
            }
            if ($isBody && $this->isEarlyReturn($statement)) {
                $condition = $this->part($statement, fn(): array|bool => $this->negate($this->condition($statement->cond)));
                $rest = array_slice($statements, $index + 1);
                if ($condition instanceof Dynamic) {
                    $operations[] = $condition;
                    array_push($operations, ...$this->statements($rest, true));
                } elseif ($condition !== false) {
                    array_push($operations, ...$this->conditional($condition, $this->statements($rest, true)));
                }
                break;
            }
            $snapshot = [$this->variables, $this->setAfter, $this->writes, $this->unfinished];
            try {
                $new = $this->statement($statement);
            } catch (\Throwable $exception) {
                [$this->variables, $this->setAfter, $this->writes, $this->unfinished] = $snapshot;
                $this->forgetVariables($statement);
                $this->writes[] = null;
                $new = [$this->unfinished($statement, $exception)];
            }
            array_push($operations, ...$new);
        }
        return $operations;
    }

    private function isReturnWithoutEffect(Stmt\Return_ $statement): bool
    {
        return $statement->expr === null || !$statement->expr instanceof Expr\Assign && !$statement->expr instanceof Expr\CallLike;
    }

    private function isEarlyReturn(Stmt $statement): bool
    {
        return $statement instanceof Stmt\If_ && $statement->elseifs === [] && $statement->else === null
            && count($statement->stmts) === 1 && $statement->stmts[0] instanceof Stmt\Return_ && $statement->stmts[0]->expr === null;
    }

    /**
     * A statement that could not be translated may have changed any variable it assigns.
     */
    private function forgetVariables(Node $statement): void
    {
        $variables = (new \PhpParser\NodeFinder())->findInstanceOf($statement, Expr\Variable::class);
        foreach ($variables as $variable) {
            if (is_string($variable->name)) {
                unset($this->variables[$variable->name]);
            }
        }
    }

    /**
     * @return list<array|Dynamic> Operations
     */
    private function statement(Stmt $statement): array
    {
        return match (true) {
            $statement instanceof Stmt\Declare_, $statement instanceof Stmt\Use_, $statement instanceof Stmt\GroupUse, $statement instanceof Stmt\Nop => [],
            $statement instanceof Stmt\InlineHTML && trim($statement->value) === '' => [],
            $statement instanceof Stmt\Expression => $this->expression($statement->expr),
            $statement instanceof Stmt\If_ => $this->if($statement),
            $statement instanceof Stmt\Foreach_ => $this->foreach($statement),
            $statement instanceof Stmt\Unset_ => $this->unset($statement),
            default => throw new Unsupported($statement, 'no counterpart for this kind of statement'),
        };
    }

    private function expression(Expr $expression): array
    {
        if ($expression instanceof Expr\BinaryOp\LogicalOr || $expression instanceof Expr\BinaryOp\BooleanOr) {
            // defined('TYPO3') or die();
            if ($expression->right instanceof Expr\Exit_ && $this->condition($expression->left) === true) {
                return [];
            }
            throw new Unsupported($expression, 'no counterpart for this condition');
        }
        if ($expression instanceof Expr\FuncCall) {
            return $this->callClosure($expression);
        }
        if ($expression instanceof Expr\StaticCall) {
            return [$this->method($expression)[0]];
        }
        if ($expression instanceof Expr\Assign) {
            return $this->assign($expression);
        }
        if ($expression instanceof Expr\AssignOp\Concat && ($path = $this->target($expression->var)) !== null) {
            $value = $this->value($expression->expr);
            return [$this->operation('concat', $path, is_scalar($value) ? (string)$value : $value)];
        }
        if ($expression instanceof Expr\AssignOp\Coalesce && ($path = $this->target($expression->var)) !== null) {
            $reference = $this->reference($expression->var);
            return [['when' => ['not' => ['isset' => $reference]]] + $this->operation('set', $path, $this->value($expression->expr))];
        }
        if ($expression instanceof Expr\AssignOp\Concat && $expression->var instanceof Expr\Variable && is_string($expression->var->name)) {
            $value = $this->data($expression->var) . $this->data($expression->expr);
            $this->setVariable($expression->var->name, $value);
            return [];
        }
        throw new Unsupported($expression, 'no counterpart for this expression');
    }

    private function assign(Expr\Assign $assign): array
    {
        $variable = $assign->var;
        if ($variable instanceof Expr\Variable && is_string($variable->name)) {
            $operations = [];
            if ($assign->expr instanceof Expr\Closure) {
                $value = $assign->expr;
            } elseif ($assign->expr instanceof Expr\StaticCall && $this->isMethod($assign->expr, ExtensionUtility::class, 'registerPlugin')) {
                [$operation, $value] = $this->method($assign->expr);
                $operations[] = $operation;
            } else {
                $value = $this->value($assign->expr);
            }
            $this->setVariable($variable->name, $value);
            return $operations;
        }
        $isAppend = $variable instanceof Expr\ArrayDimFetch && $variable->dim === null;
        $target = $isAppend ? $variable->var : $variable;
        $path = $this->target($target);
        if ($path === null) {
            return $this->assignElement($variable, $assign->expr);
        }
        if ($isAppend) {
            return [$this->operation('append', $path, $this->value($assign->expr))];
        }
        $call = $assign->expr;
        if ($this->isFunction($call, 'array_replace_recursive') && count($call->args) >= 2
            && $this->pathOf($call->args[0]->value) === $this->pathOf($target)
        ) {
            return array_map(
                fn(Arg $argument): array => $this->operation('merge', $path, $this->array($argument->value)),
                array_slice($call->args, 1)
            );
        }
        if ($path === []) {
            throw new Unsupported($assign, 'the whole configuration cannot be replaced');
        }
        return [$this->operation('set', $path, $this->value($assign->expr))];
    }

    /**
     * `$variable['a']['b'] = …` and `$variable['a'][] = …` on data.
     */
    private function assignElement(Expr $target, Expr $value): array
    {
        $keys = [];
        $variable = $target;
        while ($variable instanceof Expr\ArrayDimFetch) {
            array_unshift($keys, $variable->dim === null ? null : $this->key($variable->dim));
            $variable = $variable->var;
        }
        if (!$variable instanceof Expr\Variable || !is_string($variable->name) || $keys === []) {
            throw new Unsupported($target, 'no counterpart for a change of this value');
        }
        $array = array_key_exists($variable->name, $this->variables) ? $this->value($variable) : [];
        $new = $this->value($value);
        $element = &$array;
        foreach ($keys as $key) {
            if ($element !== null && !is_array($element)) {
                throw new Unsupported($target, 'a value that is only known later cannot be changed');
            }
            if ($key === null) {
                $element[] = null;
                $key = array_key_last($element);
            }
            $element = &$element[$key];
        }
        $element = $new;
        $this->setVariable($variable->name, $array);
        return [];
    }

    private function setVariable(string $name, mixed $value): void
    {
        $this->variables[$name] = $value;
        $this->setAfter[$name] = count($this->writes);
    }

    private function if(Stmt\If_ $if): array
    {
        $condition = $this->condition($if->cond);
        $else = match (true) {
            $if->elseifs !== [] => [new Stmt\If_($if->elseifs[0]->cond, [
                'stmts' => $if->elseifs[0]->stmts,
                'elseifs' => array_slice($if->elseifs, 1),
                'else' => $if->else,
            ], $if->elseifs[0]->getAttributes())],
            default => $if->else->stmts ?? [],
        };
        if (is_bool($condition)) {
            return $this->statements($condition ? $if->stmts : $else);
        }
        $before = $this->variables;
        $operations = $this->statements($if->stmts);
        $changed = $this->changedVariables($before);
        $this->variables = $before;
        $elseOperations = $this->statements($else);
        $changed += $this->changedVariables($before);
        $this->variables = array_diff_key($before, $changed);
        // if (empty($path)) { $path = …; }
        if ($else === [] && $if->cond instanceof Expr\Empty_ && count($operations) === 1 && isset($operations[0]['set'])
            && $operations[0]['set']['path'] === $this->target($if->cond->expr)
        ) {
            return [['setIfEmpty' => $operations[0]['set']]];
        }
        return $this->conditional($condition, $operations, $elseOperations);
    }

    /**
     * @return array<string, mixed> Variables with another value or none, which depend on the condition now
     */
    private function changedVariables(array $before): array
    {
        $names = array_keys($before + $this->variables);
        return array_filter(array_flip($names), fn(int|string $index): bool => !array_key_exists($names[$index], $before)
            || !array_key_exists($names[$index], $this->variables) || $before[$names[$index]] !== $this->variables[$names[$index]]);
    }

    private function conditional(array|bool $condition, array $operations, array $else = []): array
    {
        if (is_bool($condition)) {
            return $condition ? $operations : $else;
        }
        if ($operations === [] && $else === []) {
            return [];
        }
        if ($operations === []) {
            return $this->conditional($this->negate($condition), $else);
        }
        $entry = ['when' => $condition];
        $only = count($operations) === 1 && is_array($operations[0]) && !isset($operations[0]['when']) ? $operations[0] : ['operations' => $operations];
        return [$entry + $only + ($else === [] ? [] : ['else' => $else])];
    }

    private function foreach(Stmt\Foreach_ $foreach): array
    {
        $values = $this->value($foreach->expr);
        if (!is_array($values)) {
            throw new Unsupported($foreach->expr, 'the values of the loop are only known later');
        }
        if ($foreach->byRef || !$foreach->valueVar instanceof Expr\Variable || !is_string($foreach->valueVar->name)
            || $foreach->keyVar !== null && (!$foreach->keyVar instanceof Expr\Variable || !is_string($foreach->keyVar->name))
        ) {
            throw new Unsupported($foreach, 'no counterpart for this kind of loop');
        }
        $operations = [];
        foreach ($values as $key => $value) {
            $this->setVariable($foreach->valueVar->name, $value);
            if ($foreach->keyVar !== null) {
                $this->setVariable($foreach->keyVar->name, $key);
            }
            $count = count($this->unfinished);
            array_push($operations, ...$this->statements($foreach->stmts));
            if (count($this->unfinished) > $count) {
                throw new Unsupported($foreach, $this->unfinished[$count]['reason']);
            }
        }
        return $operations;
    }

    private function unset(Stmt\Unset_ $unset): array
    {
        $operations = [];
        foreach ($unset->vars as $variable) {
            if ($variable instanceof Expr\Variable && is_string($variable->name)) {
                unset($this->variables[$variable->name]);
                continue;
            }
            $path = $this->target($variable);
            if ($path === null || $path === []) {
                throw new Unsupported($variable, 'no counterpart for the removal of this value');
            }
            $this->writes[] = $path;
            $operations[] = ['unset' => ['path' => $path]];
        }
        return $operations;
    }

    /**
     * `call_user_func(function () {…})`, `(function () {…})()` and `$function()`.
     */
    private function callClosure(Expr\FuncCall $call): array
    {
        $arguments = $call->args;
        $closure = $call->name;
        if ($this->isFunction($call, 'call_user_func')) {
            $closure = array_shift($arguments)->value;
        }
        if ($closure instanceof Expr\Variable && is_string($closure->name)) {
            $closure = $this->variables[$closure->name] ?? null;
        }
        if (!$closure instanceof Expr\Closure || $closure->byRef) {
            throw new Unsupported($call, 'no counterpart for a call of this function');
        }
        $variables = [];
        foreach ($closure->uses as $use) {
            if ($use->byRef) {
                throw new Unsupported($call, 'no counterpart for a variable by reference');
            }
            $variables[$use->var->name] = $this->value($use->var);
        }
        foreach ($closure->params as $index => $parameter) {
            $argument = $arguments[$index] ?? null;
            if ($parameter->byRef || $parameter->variadic || $argument?->name !== null || $argument?->unpack === true) {
                throw new Unsupported($call, 'no counterpart for these arguments');
            }
            $variables[$parameter->var->name] = $this->value($argument->value ?? $parameter->default ?? throw new Unsupported($call, 'an argument is missing'));
        }
        $outer = [$this->variables, $this->setAfter];
        $this->variables = $variables;
        $this->setAfter = array_fill_keys(array_keys($variables), count($this->writes));
        $operations = $this->statements($closure->stmts, true);
        [$this->variables, $this->setAfter] = $outer;
        return $operations;
    }

    /**
     * @return array{0: array, 1: ?string} The operation and what the method returns
     */
    private function method(Expr\StaticCall $call): array
    {
        $class = $call->class instanceof Name ? $call->class->toString() : '';
        $name = $call->name instanceof Node\Identifier ? $call->name->toString() : '';
        $root = self::METHODS[$class][$name] ?? null;
        if ($root === null) {
            throw new Unsupported($call, 'no operation for this method');
        }
        if ($root !== $this->kind->root()) {
            throw new Unsupported($call, 'this method has no effect in this file');
        }
        $parameters = (new \ReflectionMethod($class, $name))->getParameters();
        $arguments = [];
        foreach ($call->args as $index => $argument) {
            if (!$argument instanceof Arg || $argument->unpack) {
                throw new Unsupported($call, 'no counterpart for these arguments');
            }
            $matching = $argument->name === null
                ? [$parameters[$index] ?? null]
                : array_values(array_filter($parameters, static fn(\ReflectionParameter $parameter): bool => $parameter->getName() === $argument->name->toString()));
            $parameter = $matching[0] ?? throw new Unsupported($call, 'the method has no such parameter');
            $value = $this->value($argument->value);
            $types = explode('|', ltrim((string)($parameter->getType() ?? 'string|null'), '?'));
            $type = get_debug_type($value);
            if (!$value instanceof Dynamic && !in_array($type, $types, true) && !($type === 'null' && $parameter->allowsNull())) {
                throw new Unsupported($argument, 'the argument ' . $parameter->getName() . ' is of type ' . $type);
            }
            if (!$parameter->isDefaultValueAvailable() || $parameter->getDefaultValue() !== $value) {
                $arguments[$parameter->getName()] = $value;
            }
        }
        foreach ($parameters as $parameter) {
            if (!$parameter->isOptional() && !array_key_exists($parameter->getName(), $arguments)) {
                throw new Unsupported($call, 'the argument ' . $parameter->getName() . ' is missing');
            }
        }
        $result = null;
        if ($name === 'registerPlugin') {
            foreach (['extensionName', 'pluginName'] as $part) {
                if (!is_string($arguments[$part])) {
                    throw new Unsupported($call, 'the name of the plugin is only known later');
                }
            }
            $result = strtolower(str_replace(['_', ' '], '', $arguments['extensionName'])) . '_' . strtolower($arguments['pluginName']);
        }
        $this->writes[] = null;
        return [[$name => $arguments], $result];
    }

    private function operation(string $name, array $path, mixed $value): array
    {
        $this->writes[] = $path;
        return [$name => ['path' => $path, 'value' => $value]];
    }

    // Conditions

    /**
     * The condition in YAML, or its result if it does not depend on the instance.
     */
    private function condition(Expr $expression): array|bool
    {
        if ($expression instanceof Expr\BooleanNot) {
            return $this->negate($this->condition($expression->expr));
        }
        if ($expression instanceof Expr\Cast\Bool_) {
            return $this->condition($expression->expr);
        }
        if ($expression instanceof Expr\BinaryOp\BooleanAnd || $expression instanceof Expr\BinaryOp\LogicalAnd) {
            return $this->combine('all', $expression->left, $expression->right);
        }
        if ($expression instanceof Expr\BinaryOp\BooleanOr || $expression instanceof Expr\BinaryOp\LogicalOr) {
            return $this->combine('any', $expression->left, $expression->right);
        }
        if ($expression instanceof Expr\Isset_) {
            $conditions = array_map(fn(Expr $variable): array => ['isset' => $this->reference($variable)
                ?? throw new Unsupported($variable, 'no counterpart for this check')], $expression->vars);
            return count($conditions) === 1 ? $conditions[0] : ['all' => $conditions];
        }
        if ($expression instanceof Expr\Empty_) {
            $reference = $this->reference($expression->expr);
            return $reference !== null ? ['not' => ['enabled' => $reference]] : $this->negate($this->condition($expression->expr));
        }
        if ($this->isFunction($expression, 'defined')) {
            return $this->data($expression->args[0]->value) === 'TYPO3'
                ? true
                : throw new Unsupported($expression, 'the constant is only known in PHP');
        }
        if ($this->isFunction($expression, 'is_array')) {
            $argument = $expression->args[0]->value;
            if ($argument instanceof Expr\BinaryOp\Coalesce && !is_array($this->data($argument->right))) {
                $argument = $argument->left;
            }
            $reference = $this->reference($argument);
            return $reference !== null ? ['isArray' => $reference] : is_array($this->data($argument));
        }
        if ($expression instanceof Expr\StaticCall && $this->isMethod($expression, ExtensionManagementUtility::class, 'isLoaded')) {
            return ['extension' => $this->data($expression->args[0]->value)];
        }
        if ($expression instanceof Expr\MethodCall && $expression->var instanceof Expr\StaticCall
            && $this->isMethod($expression->var, Environment::class, 'getContext') && $expression->name instanceof Node\Identifier
        ) {
            $context = ['isDevelopment' => 'Development', 'isProduction' => 'Production', 'isTesting' => 'Testing'][$expression->name->toString()] ?? null;
            return ['context' => $context ?? throw new Unsupported($expression, 'no counterpart for this check of the context')];
        }
        $value = $this->value($expression);
        if (!$value instanceof Dynamic) {
            return (bool)$value;
        }
        if ($value->condition !== null) {
            return $value->condition;
        }
        $reference = $value->yaml['$get'] ?? throw new Unsupported($expression, 'no counterpart for this condition');
        $default = $reference['default'] ?? null;
        if ($default instanceof Dynamic || $default) {
            throw new Unsupported($expression, 'no counterpart for a default value that is true');
        }
        unset($reference['default']);
        return ['enabled' => $reference];
    }

    private function negate(array|bool $condition): array|bool
    {
        return is_bool($condition) ? !$condition : $condition['not'] ?? ['not' => $condition];
    }

    private function combine(string $name, Expr $leftExpression, Expr $rightExpression): array|bool
    {
        // The result that decides alone: false for "all", true for "any"
        $decisive = $name === 'any';
        $left = $this->condition($leftExpression);
        if ($left === $decisive) {
            return $decisive;
        }
        $right = $this->condition($rightExpression);
        return match (true) {
            $right === $decisive => $decisive,
            is_bool($left) => $right,
            is_bool($right) => $left,
            default => [$name => [...$left[$name] ?? [$left], ...$right[$name] ?? [$right]]],
        };
    }

    // Values

    /**
     * Data, possibly with Dynamic in it.
     */
    private function value(Expr $expression): mixed
    {
        return match (true) {
            $expression instanceof Scalar\String_, $expression instanceof Scalar\Int_, $expression instanceof Scalar\Float_ => $expression->value,
            $expression instanceof Scalar\InterpolatedString => implode('', array_map(
                fn(Node $part): string => $part instanceof Node\InterpolatedStringPart ? $part->value : (string)$this->data($part),
                $expression->parts
            )),
            $expression instanceof Expr\Array_ => $this->arrayLiteral($expression),
            $expression instanceof Expr\Variable => $this->variable($expression),
            $expression instanceof Expr\ConstFetch => $this->constant($expression),
            $expression instanceof Expr\ClassConstFetch => $this->classConstant($expression),
            $expression instanceof Expr\PropertyFetch => $this->enumProperty($expression),
            $expression instanceof Expr\ArrayDimFetch => $this->element($expression),
            $expression instanceof Expr\BinaryOp\Coalesce => $this->coalesce($expression),
            $expression instanceof Expr\BinaryOp\BooleanAnd, $expression instanceof Expr\BinaryOp\BooleanOr, $expression instanceof Expr\BooleanNot,
            $expression instanceof Expr\Isset_, $expression instanceof Expr\Empty_ => $this->choice($this->condition($expression), true, false),
            $expression instanceof Expr\BinaryOp => $this->calculate($expression),
            $expression instanceof Expr\Ternary => $this->ternary($expression),
            $expression instanceof Expr\Cast => $this->cast($expression),
            $expression instanceof Expr\UnaryMinus => -$this->data($expression->expr),
            $expression instanceof Expr\UnaryPlus => +$this->data($expression->expr),
            $expression instanceof Expr\BitwiseNot => ~$this->data($expression->expr),
            $expression instanceof Expr\FuncCall => $this->function($expression),
            $expression instanceof Expr\New_ => $this->selectItem($expression),
            $expression instanceof Expr\MethodCall => $this->methodCall($expression),
            $expression instanceof Expr\StaticCall && $this->isMethod($expression, ExtensionManagementUtility::class, 'isLoaded')
                => $this->choice($this->condition($expression), true, false),
            default => throw new Unsupported($expression, 'the value is only known in PHP'),
        };
    }

    /**
     * A value that does not depend on the instance.
     */
    private function data(Expr $expression): mixed
    {
        $value = $this->value($expression);
        $isDynamic = static function (mixed $value) use (&$isDynamic): bool {
            return $value instanceof Dynamic || is_array($value) && array_filter($value, $isDynamic) !== [];
        };
        return $isDynamic($value) ? throw new Unsupported($expression, 'the value is only known when the configuration is loaded') : $value;
    }

    private function array(Expr $expression): array
    {
        $value = $this->value($expression);
        return is_array($value) ? $value : throw new Unsupported($expression, 'this has to be an array');
    }

    private function key(Expr $expression): int|string
    {
        $key = $this->data($expression);
        if (!is_scalar($key) && $key !== null) {
            throw new Unsupported($expression, 'this is no key of an array');
        }
        return array_key_first([$key => true]);
    }

    private function arrayLiteral(Expr\Array_ $literal): array
    {
        $result = [];
        foreach ($literal->items as $item) {
            if ($item === null || $item->byRef) {
                throw new Unsupported($literal, 'no counterpart for this array');
            }
            if ($item->unpack) {
                $result = [...$result, ...$this->array($item->value)];
                continue;
            }
            $value = $this->kind->hasOperations() ? $this->value($item->value) : $this->part($item->value, fn(): mixed => $this->value($item->value));
            if ($item->key === null) {
                $result[] = $value;
            } else {
                $result[$this->key($item->key)] = $value;
            }
        }
        if (array_intersect_key($result, ['$get' => 1, '$if' => 1, '$unfinished' => 1]) !== []) {
            throw new Unsupported($literal, 'the key has a meaning in YAML');
        }
        return $result;
    }

    private function variable(Expr\Variable $variable): mixed
    {
        if (!is_string($variable->name) || !array_key_exists($variable->name, $this->variables)) {
            throw new Unsupported($variable, 'the variable has no value that is known here');
        }
        $value = $this->variables[$variable->name];
        if ($value instanceof Expr\Closure) {
            throw new Unsupported($variable, 'a function is no value');
        }
        foreach ($this->reads($value) as $read) {
            foreach (array_slice($this->writes, $this->setAfter[$variable->name]) as $write) {
                $length = min(count($read), count($write ?? []));
                if ($write === null || array_slice($read, 0, $length) === array_slice($write, 0, $length)) {
                    throw new Unsupported($variable, 'the configuration may have changed since the variable was set');
                }
            }
        }
        return $value;
    }

    /**
     * The paths a value refers to in what the operations change.
     *
     * @return list<array>
     */
    private function reads(mixed $value): array
    {
        if ($value instanceof Dynamic) {
            return [...$this->reads($value->yaml), ...$this->reads($value->condition)];
        }
        if (!is_array($value)) {
            return [];
        }
        $name = $this->kind === Kind::Localconf ? 'conf' : 'tca';
        $reads = isset($value[$name]) && is_array($value[$name]) && array_is_list($value[$name]) ? [$value[$name]] : [];
        if ($name === 'conf' && isset($value['extensionConfiguration'])) {
            $reads[] = ['EXTENSIONS', ...$value['extensionConfiguration']];
        }
        return array_merge($reads, ...array_map($this->reads(...), array_values($value)));
    }

    private function constant(Expr\ConstFetch $constant): mixed
    {
        $name = $constant->name->toString();
        // The PHP_* constants depend on the machine
        if (preg_match('/^(PHP_(?!INT_)|DIRECTORY_|PATH_)/', $name) === 1 || !defined($name)) {
            throw new Unsupported($constant, 'the constant is only known in PHP');
        }
        return constant($name);
    }

    private function classConstant(Expr\ClassConstFetch $constant): mixed
    {
        if (!$constant->class instanceof Name || !$constant->name instanceof Node\Identifier || $constant->class->isSpecialClassName()) {
            throw new Unsupported($constant, 'the constant is only known in PHP');
        }
        $class = $constant->class->toString();
        $name = $constant->name->toString();
        if (strtolower($name) === 'class') {
            return $class;
        }
        if (!class_exists($class) && !interface_exists($class)) {
            throw new Unsupported($constant, 'the class ' . $class . ' was not found');
        }
        $value = constant($class . '::' . $name);
        if (is_object($value) && !$value instanceof \BackedEnum) {
            throw new Unsupported($constant, 'an object is no data');
        }
        return $value;
    }

    private function enumProperty(Expr\PropertyFetch $fetch): int|string
    {
        $case = $this->value($fetch->var);
        $name = $fetch->name instanceof Node\Identifier ? $fetch->name->toString() : '';
        if (!$case instanceof \BackedEnum || !in_array($name, ['name', 'value'], true)) {
            throw new Unsupported($fetch, 'the value is only known in PHP');
        }
        return $case->$name;
    }

    private function element(Expr\ArrayDimFetch $fetch): mixed
    {
        $reference = $this->reference($fetch);
        if ($reference !== null) {
            return new Dynamic(['$get' => $reference]);
        }
        $array = $this->value($fetch->var);
        $key = $fetch->dim === null ? null : $this->key($fetch->dim);
        if (!is_array($array) || $key === null || !array_key_exists($key, $array)) {
            throw new Unsupported($fetch, 'the value is not known here');
        }
        return $array[$key];
    }

    private function coalesce(Expr\BinaryOp\Coalesce $coalesce): mixed
    {
        $reference = $this->reference($coalesce->left);
        if ($reference === null) {
            throw new Unsupported($coalesce, 'no counterpart for a default of this value');
        }
        return new Dynamic(['$get' => $reference + ['default' => $this->value($coalesce->right)]]);
    }

    private function ternary(Expr\Ternary $ternary): mixed
    {
        if ($ternary->if !== null) {
            return $this->choice($this->condition($ternary->cond), $this->value($ternary->if), $this->value($ternary->else));
        }
        // $value ?: $else and ($value ?? '') ?: $else
        $condition = $this->condition($ternary->cond);
        $value = is_bool($condition) ? $this->value($ternary->cond) : new Dynamic(['$get' => $condition['enabled']
            ?? throw new Unsupported($ternary, 'no counterpart for this condition')]);
        return $this->choice($condition, $value, $this->value($ternary->else));
    }

    private function choice(array|bool $condition, mixed $then, mixed $else): mixed
    {
        if (is_bool($condition)) {
            return $condition ? $then : $else;
        }
        $yaml = ['$if' => ['when' => $condition, 'then' => $then, 'else' => $else]];
        return new Dynamic($yaml, match ([$then, $else]) {
            [true, false] => $condition,
            [false, true] => $this->negate($condition),
            default => null,
        });
    }

    private function calculate(Expr\BinaryOp $operation): mixed
    {
        if ($operation instanceof Expr\BinaryOp\Plus) {
            $left = $this->value($operation->left);
            $right = $this->value($operation->right);
            if (is_array($left) && is_array($right)) {
                return $left + $right;
            }
        }
        $left = $this->data($operation->left);
        $right = $this->data($operation->right);
        return match (true) {
            $operation instanceof Expr\BinaryOp\Concat => $left . $right,
            $operation instanceof Expr\BinaryOp\Plus => $left + $right,
            $operation instanceof Expr\BinaryOp\Minus => $left - $right,
            $operation instanceof Expr\BinaryOp\Mul => $left * $right,
            $operation instanceof Expr\BinaryOp\Div => $left / $right,
            $operation instanceof Expr\BinaryOp\BitwiseOr => $left | $right,
            $operation instanceof Expr\BinaryOp\BitwiseAnd => $left & $right,
            $operation instanceof Expr\BinaryOp\Identical => $left === $right,
            $operation instanceof Expr\BinaryOp\NotIdentical => $left !== $right,
            default => throw new Unsupported($operation, 'no counterpart for this calculation'),
        };
    }

    private function cast(Expr\Cast $cast): mixed
    {
        $value = $this->data($cast->expr);
        return match (true) {
            $cast instanceof Expr\Cast\String_ => (string)$value,
            $cast instanceof Expr\Cast\Int_ => (int)$value,
            $cast instanceof Expr\Cast\Double => (float)$value,
            $cast instanceof Expr\Cast\Bool_ => (bool)$value,
            $cast instanceof Expr\Cast\Array_ => (array)$value,
            default => throw new Unsupported($cast, 'no counterpart for this conversion'),
        };
    }

    private function function(Expr\FuncCall $call): mixed
    {
        $name = $call->name instanceof Name ? strtolower($call->name->toString()) : '';
        if ($name === 'time' && $call->args === [] && $this->kind !== Kind::Data) {
            return new Dynamic(['$get' => ['rust' => 'time']]);
        }
        if ($name === 'getenv' && count($call->args) === 1 && $this->kind !== Kind::Data) {
            return new Dynamic(['$get' => ['env' => $this->data($call->args[0]->value), 'default' => false]]);
        }
        if (in_array($name, ['is_array', 'defined'], true)) {
            return $this->choice($this->condition($call), true, false);
        }
        if (!in_array($name, self::FUNCTIONS, true)) {
            throw new Unsupported($call, 'the result of the function is only known in PHP');
        }
        $arguments = [];
        foreach ($call->args as $argument) {
            if (!$argument instanceof Arg || $argument->unpack || $argument->name !== null) {
                throw new Unsupported($call, 'no counterpart for these arguments');
            }
            // Only the first level matters, so parts may be known later
            $arguments[] = $name === 'array_merge' ? $this->array($argument->value) : $this->data($argument->value);
        }
        return $name(...$arguments);
    }

    private function selectItem(Expr\New_ $new): array
    {
        if (!$new->class instanceof Name || $new->class->toString() !== SelectItem::class) {
            throw new Unsupported($new, 'an object is no data');
        }
        $arguments = [];
        foreach ($new->args as $argument) {
            if ($argument->name === null) {
                $arguments[] = $this->data($argument->value);
            } else {
                $arguments[$argument->name->toString()] = $this->data($argument->value);
            }
        }
        return (new SelectItem(...$arguments))->toArray();
    }

    /**
     * `GeneralUtility::makeInstance(ExtensionConfiguration::class)->get('extension', 'path')`.
     */
    private function methodCall(Expr\MethodCall $call): Dynamic
    {
        $object = $call->var;
        $isConfiguration = $object instanceof Expr\New_ && $object->class instanceof Name && $object->class->toString() === ExtensionConfiguration::class
            || $object instanceof Expr\StaticCall && $this->isMethod($object, GeneralUtility::class, 'makeInstance')
                && $this->data($object->args[0]->value) === ExtensionConfiguration::class;
        if (!$isConfiguration || $this->kind === Kind::Data || !$call->name instanceof Node\Identifier || $call->name->toString() !== 'get') {
            throw new Unsupported($call, 'the result of the method is only known in PHP');
        }
        $path = array_map(fn(Arg $argument): string => $this->data($argument->value), $call->args);
        if (count($path) === 2) {
            $path = [$path[0], ...explode('/', $path[1])];
        }
        return new Dynamic(['$get' => ['extensionConfiguration' => $path]]);
    }

    // Paths below $GLOBALS

    /**
     * @return ?list<int|string|null> The keys below $GLOBALS, null for anything else
     */
    private function pathOf(Node $expression): ?array
    {
        $path = [];
        while ($expression instanceof Expr\ArrayDimFetch) {
            array_unshift($path, $expression->dim);
            $expression = $expression->var;
        }
        if (!$expression instanceof Expr\Variable || $expression->name !== 'GLOBALS' || $path === []) {
            return null;
        }
        return array_map(fn(?Expr $key): int|string => $key === null
            ? throw new Unsupported($expression, '[] is only possible at the end')
            : $this->key($key), $path);
    }

    /**
     * The path an operation changes, null if the expression is no global.
     */
    private function target(Expr $expression): ?array
    {
        $path = $this->pathOf($expression);
        if ($path === null) {
            return null;
        }
        if (array_shift($path) !== $this->kind->root()) {
            throw new Unsupported($expression, 'this global cannot be changed in this file');
        }
        return $path;
    }

    private function reference(Expr $expression): ?array
    {
        $path = $this->pathOf($expression);
        if ($path === null) {
            return null;
        }
        $global = array_shift($path);
        $reference = $this->kind->reference($global);
        if ($reference === null || $path === []) {
            throw new Unsupported($expression, 'this global is not known in this file');
        }
        return [$reference => $path];
    }

    private function isFunction(Expr $expression, string $name): bool
    {
        return $expression instanceof Expr\FuncCall && $expression->name instanceof Name && strtolower($expression->name->toString()) === $name;
    }

    private function isMethod(Expr\StaticCall $call, string $class, string $name): bool
    {
        return $call->class instanceof Name && $call->class->toString() === $class
            && $call->name instanceof Node\Identifier && $call->name->toString() === $name;
    }
}
