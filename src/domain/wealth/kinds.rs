//! Kinds of accounts and assets. Each value has one code, used in the database, in the forms and
//! in the names of the texts.

use crate::domain::coded::coded;

coded!(AccountKind {
    Pea = "pea",
    PeaPme = "pea_pme",
    Cto = "cto",
    LifeInsurance = "life_insurance",
    Per = "per",
    Pee = "pee",
    Percol = "percol",
    Crypto = "crypto",
    SavingsBook = "savings_book",
    CurrentAccount = "current_account",
    RealEstate = "real_estate",
    Other = "other",
});

coded!(TrackingMode {
    /// Quantities, valued with the prices.
    Holdings = "holdings",
    /// A value read on a statement and typed from time to time.
    ManualBalance = "manual_balance",
});

coded!(AssetKind {
    Stock = "stock",
    Etf = "etf",
    Fund = "fund",
    Bond = "bond",
    Crypto = "crypto",
    Other = "other",
});

coded!(PriceSource {
    Manual = "manual",
    CoinMarketCap = "coinmarketcap",
    Yahoo = "yahoo",
});

coded!(
    /// Prices updated together, at the same hours.
    UpdateCategory {
        Crypto = "crypto",
        Stocks = "stocks",
        Funds = "funds",
        ExchangeRates = "exchange_rates",
    }
);

coded!(
    /// Who asked for an update.
    StartedBy {
        Schedule = "schedule",
        Button = "button",
        Command = "command",
    }
);

coded!(AssetClass {
    Stocks = "stocks",
    Bonds = "bonds",
    MoneyMarket = "money_market",
    RealEstate = "real_estate",
    Commodities = "commodities",
    Crypto = "crypto",
    Mixed = "mixed",
    Other = "other",
});

coded!(Region {
    France = "france",
    Europe = "europe",
    NorthAmerica = "north_america",
    World = "world",
    Emerging = "emerging",
    AsiaPacific = "asia_pacific",
    Other = "other",
});

coded!(ContributionKind {
    Contribution = "contribution",
    /// Its amount is negative.
    Withdrawal = "withdrawal",
    /// Known balance at a date, to avoid typing years of history.
    OpeningAmount = "opening_amount",
});
