//! The sections of the application, and the switches of the optional ones.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Module {
    Wealth,
    Budget,
    Rental,
    IncomeTax,
    Loan,
}

impl Module {
    /// Order of the menu and of the home page.
    pub const ALL: [Self; 5] = [
        Self::Wealth,
        Self::Budget,
        Self::Rental,
        Self::IncomeTax,
        Self::Loan,
    ];

    /// Name in the database and in the forms.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Wealth => "wealth",
            Self::Budget => "budget",
            Self::Rental => "rental",
            Self::IncomeTax => "income_tax",
            Self::Loan => "loan",
        }
    }

    /// Address of the module, also the start of the address of each of its pages.
    pub const fn path(self) -> &'static str {
        match self {
            Self::Wealth => "/wealth",
            Self::Budget => "/budget",
            Self::Rental => "/rental",
            Self::IncomeTax => "/income-tax",
            Self::Loan => "/loan",
        }
    }

    pub const fn icon(self) -> &'static str {
        match self {
            Self::Wealth => "icons/wealth.svg",
            Self::Budget => "icons/budget.svg",
            Self::Rental => "icons/rental.svg",
            Self::IncomeTax => "icons/income-tax.svg",
            Self::Loan => "icons/loan.svg",
        }
    }

    /// Key of its name in the language files.
    pub const fn name_key(self) -> &'static str {
        match self {
            Self::Wealth => "module.wealth",
            Self::Budget => "module.budget",
            Self::Rental => "module.rental",
            Self::IncomeTax => "module.income_tax",
            Self::Loan => "module.loan",
        }
    }
}

/// Modules that follow French rules: an admin can switch each one off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleSwitches {
    pub rental: bool,
    pub income_tax: bool,
    pub loan: bool,
}

impl ModuleSwitches {
    /// Form field, module and state of each switch.
    pub const fn fields(self) -> [(&'static str, Module, bool); 3] {
        [
            (Module::Rental.code(), Module::Rental, self.rental),
            (Module::IncomeTax.code(), Module::IncomeTax, self.income_tax),
            (Module::Loan.code(), Module::Loan, self.loan),
        ]
    }

    pub const fn is_enabled(self, module: Module) -> bool {
        match module {
            Module::Wealth | Module::Budget => true,
            Module::Rental => self.rental,
            Module::IncomeTax => self.income_tax,
            Module::Loan => self.loan,
        }
    }
}
