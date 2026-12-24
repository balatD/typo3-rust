<?php

declare(strict_types=1);

namespace TYPO3Tests\TestConversion;

enum State: int
{
    case Draft = 0;
    case Public = 5;
}
