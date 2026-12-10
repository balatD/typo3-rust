<?php

/*
 * The fixed variables and functions every oracle case is evaluated against.
 * tests/oracle.rs builds the same environment in Rust.
 */

final class TestObject
{
    public $name;
    public $child;
    public $count = 3;
    public $nothing = null;
    public $items = ['x' => 1, 'y' => [2, 3]];
    public $not = 'property not';
    public $matches = 'property matches';

    public function __construct($name, $child = null)
    {
        $this->name = $name;
        $this->child = $child;
    }

    public function getName()
    {
        return $this->name;
    }

    public function getChild()
    {
        return $this->child;
    }

    public function getNothing()
    {
        return null;
    }

    public function getItems()
    {
        return $this->items;
    }

    public function identity($value = 'default')
    {
        return $value;
    }

    public function countArgs(...$args)
    {
        return count($args);
    }

    public function not()
    {
        return 'method not';
    }

    public function in()
    {
        return 'method in';
    }

    public function __toString(): string
    {
        return 'TestObject ' . $this->name;
    }

    private function hidden()
    {
        return 'hidden';
    }
}

final class PlainObject
{
    public $value = 1;
    public $list = [1];
}

final class FakeNormalizedParams
{
    public function isHttps()
    {
        return true;
    }

    public function getHttpHost()
    {
        return 'example.com';
    }
}

final class FakeRequest
{
    public function getQueryParams()
    {
        return ['mode' => 'plugin', 'id' => '17', 'override' => 'overrideAll', 'useAbsoluteUrls' => '1', 'list' => ['a' => '1']];
    }

    public function getParsedBody()
    {
        return ['pluginConfig' => 'pluginName', 'noPageTitle' => 2, 'showWebsiteTitle' => '0'];
    }

    public function getNormalizedParams()
    {
        return new FakeNormalizedParams();
    }

    public function getAttribute($name, $default = null)
    {
        return ['language' => 'en', 'routing' => null][$name] ?? $default;
    }
}

function oracleValues(): array
{
    return [
        'nothing' => null,
        'yes' => true,
        'no' => false,
        'zero' => 0,
        'one' => 1,
        'two' => 2,
        'ten' => 10,
        'neg' => -7,
        'big' => PHP_INT_MAX,
        'small' => PHP_INT_MIN,
        'half' => 0.5,
        'pi' => 3.25,
        'fzero' => 0.0,
        'nzero' => -0.0,
        'inf' => INF,
        'nan' => NAN,
        'huge' => 1e300,
        'empty' => '',
        'szero' => '0',
        'sone' => '1',
        'sten' => '10',
        'sfloat' => '1.5',
        'sexp' => '1e3',
        'spad' => ' 12 ',
        'slead' => '12abc',
        'text' => 'Hello World',
        'abc' => 'abc',
        'umlaut' => 'Grüße',
        'sbig' => '9223372036854775808',
        'snul' => "a\0b",
        'list' => [1, 2, 3],
        'strings' => ['a', 'b', 'c'],
        'mixed' => [1, '1', 1.0, true, null, 'a'],
        'emptyList' => [],
        'hash' => ['foo' => 'bar', 'baz' => ['qux' => 42, 'list' => [10, 20]], 5 => 'five', '' => 'emptykey', 'null' => null],
        'sparse' => [3 => 'c', 1 => 'a', -5 => 'neg'],
        'nested' => ['a' => ['b' => ['c' => 'deep']]],
        'obj' => new TestObject('first', new TestObject('second')),
        'same' => new TestObject('first', new TestObject('second')),
        'other' => new TestObject('other'),
        'plain' => new PlainObject(),
        'var1' => '1',
        'var2' => '2',
        'varTrue' => true,
        'varFalse' => false,
        'varArray' => ['foo' => 'bar'],
        'contextVar' => 42,
        'page' => ['uid' => 17, 'pid' => 1, 'title' => 'Home', 'is_siteroot' => 1, 'doktype' => 1, 'backend_layout' => 'pagets__default', 'nav_hide' => '0'],
        'tree' => (object)[
            'level' => 2,
            'pagelayout' => 'pagets__default',
            'rootLineIds' => [0, 1, 17],
            'rootLineParentIds' => [0, 1],
            'rootLine' => [['uid' => 1, 'title' => 'Root'], ['uid' => 17, 'title' => 'Home']],
        ],
        'request' => new FakeRequest(),
        'frontend' => (object)['user' => (object)['isLoggedIn' => true, 'userId' => 5, 'userGroupList' => '1,2', 'userGroupIds' => [1, 2]]],
        'backend' => (object)['user' => (object)['isAdmin' => false, 'isLoggedIn' => true, 'userId' => 3, 'userGroupList' => '', 'userGroupIds' => []]],
        'applicationContext' => 'Testing',
    ];
}

/**
 * @return array<string, callable> evaluators, called with the variables first
 */
function oracleFunctions(): array
{
    return [
        'testMeLowercase' => static fn ($values, $value) => strtolower($value),
        'traverse' => static function ($values, $array, $path) {
            foreach (explode('/', (string)$path) as $segment) {
                if (!is_array($array) || !array_key_exists($segment, $array)) {
                    return null;
                }
                $array = $array[$segment];
            }
            return $array;
        },
        'identity' => static fn ($values, $value = null) => $value,
        'args' => static fn ($values, ...$args) => $args,
        'has' => static fn ($values, $name) => array_key_exists($name, $values),
        'fail' => static fn ($values, $message) => throw new \RuntimeException($message),
    ];
}
