<?php

declare(strict_types=1);

namespace TYPO3Rust\ExtbaseOracle;

use TYPO3\CMS\Extbase\Attribute\FileUpload;
use TYPO3\CMS\Extbase\Domain\Model\FileReference;
use TYPO3\CMS\Extbase\DomainObject\AbstractEntity;
use TYPO3\CMS\Extbase\DomainObject\AbstractValueObject;
use TYPO3\CMS\Extbase\Persistence\ObjectStorage;
use TYPO3Tests\TypeConverterTest\Domain\Model\ExtendedCountableInterface;

/*
 * Classes the property mapper maps to; the first ones are the anonymous classes of upstream's
 * ObjectConverterTest with a name. tests/property_classes/mod.rs declares them.
 */

class PublicName
{
    public $name;
}

class ConstructorName
{
    private $name;

    public function __construct(string $name)
    {
        $this->name = $name;
    }

    public function getName(): string
    {
        return $this->name;
    }
}

class SetterName
{
    private $name;

    public function setName(string $name): void
    {
        $this->name = $name;
    }

    public function getName(): string
    {
        return $this->name;
    }
}

class Nothing {}

class EmptyConstructor
{
    public function __construct() {}
}

class UntypedConstructor
{
    public function __construct($name = null) {}
}

class UntypedSetter
{
    public function setName($name): void {}
}

class ExtendedCountable implements ExtendedCountableInterface
{
    public function count(): int
    {
        return 1;
    }
}

class HiddenName
{
    private string $name;
}

class OptionalArgument
{
    public $name;
    public $color;

    public function __construct(string $name, ?string $color = 'red')
    {
        $this->name = $name;
        $this->color = $color;
    }
}

class MandatoryArgument
{
    public $name;
    public $color;

    public function __construct(string $name, string $color)
    {
        $this->name = $name;
        $this->color = $color;
    }
}

enum Grade: string
{
    case Low = 'low';
    case High = 'high';
}

enum Size: int
{
    case Small = 1;
    case Large = 2;
}

enum Suit
{
    case Hearts;
    case Spades;
}

class Code extends AbstractValueObject
{
    protected string $code = '';

    public function __construct(string $code)
    {
        $this->code = $code;
    }

    public function getCode(): string
    {
        return $this->code;
    }
}

class Account extends AbstractEntity
{
    protected string $name = '';
    protected ?int $age = null;
    protected int $level = 0;
    protected float $ratio = 0.5;
    protected bool $active = false;
    protected bool $admin = false;
    protected array $options = [];
    protected ?\DateTime $born = null;
    protected ?\DateTimeImmutable $seen = null;
    public string $note = '';
    public int $count = 0;
    protected ?Account $parent = null;
    /** @var ObjectStorage<Account> */
    protected ObjectStorage $children;
    /** @var ObjectStorage<Code> */
    protected ObjectStorage $codes;
    protected ?Grade $grade = null;
    protected ?Code $code = null;
    protected string $secret = 'secret';
    protected string $first_name = '';
    protected string $lateText;
    protected $untyped;
    protected int|string|null $either = null;

    public function __construct()
    {
        $this->children = new ObjectStorage();
        $this->codes = new ObjectStorage();
    }

    public function getName(): string
    {
        return $this->name;
    }

    public function setName(string $name): void
    {
        $this->name = $name;
    }

    public function getAge(): ?int
    {
        return $this->age;
    }

    public function setAge(?int $age): void
    {
        $this->age = $age;
    }

    public function getLevel(): int
    {
        return $this->level;
    }

    public function setLevel(int $level): void
    {
        $this->level = $level;
    }

    public function getRatio(): float
    {
        return $this->ratio;
    }

    public function setRatio(float $ratio): void
    {
        $this->ratio = $ratio;
    }

    public function isActive(): bool
    {
        return $this->active;
    }

    public function setActive(bool $active): void
    {
        $this->active = $active;
    }

    public function isAdmin(): bool
    {
        return $this->admin;
    }

    public function getOptions(): array
    {
        return $this->options;
    }

    public function setOptions(array $options): void
    {
        $this->options = $options;
    }

    public function getBorn(): ?\DateTime
    {
        return $this->born;
    }

    public function setBorn(?\DateTime $born): void
    {
        $this->born = $born;
    }

    public function getSeen(): ?\DateTimeImmutable
    {
        return $this->seen;
    }

    public function setSeen(?\DateTimeImmutable $seen): void
    {
        $this->seen = $seen;
    }

    public function getParent(): ?Account
    {
        return $this->parent;
    }

    public function setParent(?Account $parent): void
    {
        $this->parent = $parent;
    }

    public function getChildren(): ObjectStorage
    {
        return $this->children;
    }

    public function addChild(Account $child): void
    {
        $child->setName($child->getName() . ' (added)');
        $this->children->attach($child);
    }

    public function removeChild(Account $child): void
    {
        $child->setName($child->getName() . ' (removed)');
        $this->children->detach($child);
    }

    public function getCodes(): ObjectStorage
    {
        return $this->codes;
    }

    public function setCodes(ObjectStorage $codes): void
    {
        $this->codes = $codes;
    }

    public function addCode(Code $code): void
    {
        $this->codes->attach($code);
    }

    public function getGrade(): ?Grade
    {
        return $this->grade;
    }

    public function setGrade(?Grade $grade): void
    {
        $this->grade = $grade;
    }

    public function getCode(): ?Code
    {
        return $this->code;
    }

    public function setCode(?Code $code): void
    {
        $this->code = $code;
    }

    protected function getSecret(): string
    {
        return $this->secret;
    }

    protected function setSecret(string $secret): void
    {
        $this->secret = $secret;
    }

    public function getFirstName(): string
    {
        return $this->first_name;
    }

    public function setFirstName(string $firstName): void
    {
        $this->first_name = $firstName;
    }

    public function getLateText(): string
    {
        return $this->lateText;
    }

    public function setLateText(string $lateText): void
    {
        $this->lateText = $lateText;
    }

    public function getUntyped()
    {
        return $this->untyped;
    }

    public function setUntyped($untyped): void
    {
        $this->untyped = $untyped;
    }

    public function getEither(): int|string|null
    {
        return $this->either;
    }

    public function setEither(int|string|null $either): void
    {
        $this->either = $either;
    }

    public function hasParent(): bool
    {
        return $this->parent !== null;
    }

    public function getLabel(): string
    {
        return 'label of ' . $this->name;
    }

    public function setNothing(): void {}

    public function setPair(string $first, string $second): void {}

    public function getWith(string $argument): string
    {
        return $argument;
    }
}

class SpecialAccount extends Account
{
    protected string $extra = '';

    public function getExtra(): string
    {
        return $this->extra;
    }

    public function setExtra(string $extra): void
    {
        $this->extra = $extra;
    }
}

/** Replaced by ReplacingAccount in SYS/Objects. */
class ReplacedAccount extends AbstractEntity
{
    protected string $name = '';

    public function getName(): string
    {
        return $this->name;
    }

    public function setName(string $name): void
    {
        $this->name = $name;
    }
}

class ReplacingAccount extends ReplacedAccount
{
    protected string $extra = 'replaced';
}

/** Properties with uploads that are not readable or not writable. */
class HalfUpload extends AbstractEntity
{
    #[FileUpload(validation: ['maxFiles' => 1], uploadFolder: '1:/user_upload/')]
    protected ?FileReference $withoutGetter = null;

    #[FileUpload(validation: ['maxFiles' => 1], uploadFolder: '1:/user_upload/')]
    protected ?FileReference $withoutSetter = null;

    #[FileUpload(validation: ['maxFiles' => 1], uploadFolder: '1:/user_upload/')]
    protected string $text = '';

    protected ?Account $account = null;

    public function getAccount(): ?Account
    {
        return $this->account;
    }

    public function setAccount(?Account $account): void
    {
        $this->account = $account;
    }

    public function setWithoutGetter(?FileReference $withoutGetter): void
    {
        $this->withoutGetter = $withoutGetter;
    }

    public function getWithoutSetter(): ?FileReference
    {
        return $this->withoutSetter;
    }

    public function getText(): string
    {
        return $this->text;
    }

    public function setText(string $text): void
    {
        $this->text = $text;
    }
}
