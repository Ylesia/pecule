# Glossary

French terms of the domain and their only English name in this project, so that the code, the database and the pages use the same words.

| French | English | Note |
|---|---|---|
| foyer | household | |
| membre | member | Partner1, Partner2, Shared |
| commun | shared | |
| ligne de budget | budget entry | |
| catégorie | category | |
| récurrence | recurring entry | |
| prévu / réel | expected / actual | |
| abonnement | subscription | |
| suivre / arrêter le suivi | track / stop tracking | turns a recurring entry into a subscription, or back |
| résilier / reprendre | cancel / resume | |
| hors compte | off account | paid elsewhere than on the current account |
| masquer temporairement | hide for a moment | eye button; nothing is saved |
| écriture inverse | reverse entry | negative amount: money taken back, refund |
| reste à vivre | left to live on | income minus fixed costs, tax and savings |
| taux d'épargne | savings rate | |
| patrimoine | wealth | module name |
| enveloppe | account | PEA, life insurance, savings book, wallet |
| actif | asset | |
| position | holding | |
| PRU | average cost | |
| cours | price | |
| instantané | snapshot | |
| versement / retrait | contribution / withdrawal | |
| plus-value latente | unrealised gain | |
| solde | balance | value of an account, typed by hand |
| point de départ | opening amount | known balance at a date, counted as put in that day |
| rendement annualisé | yearly return | |
| répartition / axe | allocation / axis | how the wealth is divided |
| zone | region | |
| courbe | curve | |
| capital investi | capital invested | |
| locatif | rental | module name |
| régime | tax regime | |
| micro-foncier, foncier réel, micro-BIC, LMNP au réel | unchanged | French rental tax regimes |
| amortissement (bien) | depreciation | |
| amortissement (prêt) | repayment schedule | never "amortisation" for both |
| TMI | marginal tax rate | |
| prélèvements sociaux | social contributions | |
| impôts | income tax | module name |
| taux de prélèvement à la source | withholding rate | |
| quotient familial | family quotient | |
| décote | low-tax relief | |
| crédit | loan | module name |
| mensualité | monthly payment | |
| TAEG | APR | |
| échéance | payment | one month of a loan; `number`, `interest`, `principal`, `insurance` |
| capital restant dû | remaining capital | |
| remboursement anticipé | prepayment | |
| indemnité de remboursement anticipé | early fee | |
| barème | tax parameters of a year | the income tax scale is "brackets" |
| nu / meublé | unfurnished / furnished | `Letting` |
| montage | financing | cost, loan and rent for one way of letting |
| bien déjà détenu | owned property | the opposite of a purchase |
| report (déficit) | carry-over | |
| stock (amortissement) | depreciation stock | |
| revente | sale | |
| surtaxe (plus-value) | surtax | |
| encadrement des loyers | rent control | |
| DPE | energy class | |
| tranche | bracket | |
| parts | household shares | |
| déclarant | filer | |
| frais professionnels | work expenses | |
| heures supplémentaires exonérées | overtime | |
| niches fiscales | tax breaks | |
| prélèvement forfaitaire (PFU) | flat tax | |
| avis d'imposition | tax notice | |
| taux d'effort | debt-to-income ratio | |
| paramètre fiscal | tax parameter | one value per year |
| journal des modifications | change log | what was done in the admin pages |
| historique des cours | price history | the daily prices |
| pictogramme | drawing | on screen; `pictogram` in the code |
| panne d'une source | price incident | |
| requête IA | agent proposal | |
| jeton | token | |

## Modules

`core` stays the shared code; the others are the switchable modules and their URL prefix.

| French | English module | URL | Rust module |
|---|---|---|---|
| `core` | core | — | `core` |
| `budget` | budget | /budget | `budget` |
| `patrimoine` | wealth | /wealth | `wealth` |
| `locatif` | rental | /rental | `rental` |
| `impots` | income-tax | /income-tax | `income_tax` |
| `credit` | loan | /loan | `loan` |
| `agent` | agent | — | `agent` |


## Tax parameter keys

67 keys, one value per year each. The French key is the one of the recorded figures in `tests/golden/`.

| French key | English key | French label |
|---|---|---|
| `ps_foncier` | `rental_income_social_rate` | PS sur revenus fonciers (%) |
| `ps_bic_lmnp` | `furnished_social_rate` | PS sur BIC LMNP (%) |
| `micro_foncier_abattement` | `micro_foncier_allowance` | Micro-foncier : abattement (%) |
| `micro_foncier_plafond` | `micro_foncier_ceiling` | Micro-foncier : plafond de loyers (€) |
| `micro_bic_abattement` | `micro_bic_allowance` | Micro-BIC meublé : abattement (%) |
| `micro_bic_plafond` | `micro_bic_ceiling` | Micro-BIC meublé : plafond de recettes (€) |
| `deficit_foncier_plafond` | `rental_deficit_income_cap` | Déficit foncier imputable sur le revenu global (€/an) |
| `deficit_foncier_duree_report` | `rental_deficit_carry_years` | Déficit foncier : durée de report (années) |
| `deficit_bic_duree_report` | `furnished_deficit_carry_years` | Déficit LMNP : durée de report (années) |
| `foncier_frais_forfaitaires` | `foncier_flat_management_fee` | Foncier réel : frais de gestion forfaitaires (€/an) |
| `lmnp_amort_taux_max` | `lmnp_depreciation_max_rate` | LMNP réel : plafond annuel d'amortissement (% de la base ; 0 = aucun) |
| `lmnp_amort_plafond_foyer` | `lmnp_depreciation_household_cap` | LMNP réel : plafond d'amortissement par foyer (€/an ; 0 = aucun) |
| `lmnp_amort_report_autorise` | `lmnp_depreciation_carry_allowed` | LMNP réel : report de l'amortissement non déduit (1 = oui, 0 = non) |
| `lmnp_amort_stock_limite_annee` | `lmnp_depreciation_stock_last_year` | LMNP réel : dernière année d'usage du stock reporté (0 = sans limite) |
| `lmnp_amort_plafond_inclut_mobilier` | `lmnp_depreciation_cap_includes_furniture` | LMNP réel : plafond appliqué aussi au mobilier (1 = oui, 0 = non) |
| `lmp_seuil_recettes` | `lmp_revenue_threshold` | Seuil de recettes LMP (€/an) |
| `pv_ir_taux` | `property_gain_income_tax_rate` | Plus-value immobilière : taux d'IR (%) |
| `pv_ps_taux` | `property_gain_social_rate` | Plus-value immobilière : prélèvements sociaux (%) |
| `pv_forfait_frais_acquisition` | `property_gain_flat_purchase_costs` | Plus-value : forfait frais d'acquisition (% du prix d'achat) |
| `pv_forfait_travaux` | `property_gain_flat_works` | Plus-value : forfait travaux après 5 ans (% du prix d'achat) |
| `dpe_interdiction_g` | `energy_class_g_ban_year` | DPE G : location interdite à partir de l'année (0 = jamais) |
| `dpe_interdiction_f` | `energy_class_f_ban_year` | DPE F : location interdite à partir de l'année (0 = jamais) |
| `dpe_interdiction_e` | `energy_class_e_ban_year` | DPE E : location interdite à partir de l'année (0 = jamais) |
| `dpe_gel_loyers_f_g` | `energy_class_fg_rent_freeze_year` | DPE F et G : loyers gelés à partir de l'année (0 = jamais) |
| `ir_seuil_11` | `income_tax_threshold_11` | IR : seuil de la tranche à 11 % (€ par part) |
| `ir_seuil_30` | `income_tax_threshold_30` | IR : seuil de la tranche à 30 % (€ par part) |
| `ir_seuil_41` | `income_tax_threshold_41` | IR : seuil de la tranche à 41 % (€ par part) |
| `ir_seuil_45` | `income_tax_threshold_45` | IR : seuil de la tranche à 45 % (€ par part) |
| `ir_qf_plafond_demi_part` | `family_quotient_half_share_cap` | IR : gain maximal du quotient familial (€ par demi-part) |
| `ir_decote_seul` | `low_tax_relief_single` | IR : forfait de décote, personne seule (€) |
| `ir_decote_couple` | `low_tax_relief_couple` | IR : forfait de décote, couple (€) |
| `ir_decote_taux` | `low_tax_relief_rate` | IR : taux de la décote (% de l'impôt brut) |
| `ir_seuil_recouvrement` | `collection_threshold_before_credits` | IR : impôt avant crédits non réclamé en dessous de (€) |
| `ir_seuil_recouvrement_apres_credits` | `collection_threshold_after_credits` | IR : impôt après crédits non réclamé en dessous de (€) |
| `ir_frais_pro_taux` | `work_expenses_rate` | IR : frais professionnels forfaitaires (% du salaire) |
| `ir_frais_pro_min` | `work_expenses_min` | IR : frais professionnels forfaitaires, minimum (€) |
| `ir_frais_pro_max` | `work_expenses_max` | IR : frais professionnels forfaitaires, maximum (€) |
| `ir_heures_sup_plafond` | `overtime_exemption_cap` | IR : heures supplémentaires exonérées, plafond (€/an) |
| `ir_pension_enfant_majeur_max` | `adult_child_support_max` | IR : pension déductible par enfant majeur, maximum (€/an) |
| `ir_per_plancher` | `per_deduction_floor` | IR : PER, plancher de déduction (€/an) |
| `ir_per_plafond` | `per_deduction_cap` | IR : PER, plafond de déduction (€/an) |
| `ir_per_taux` | `per_salary_rate` | IR : PER, part du salaire déductible (%) |
| `ir_domicile_taux` | `home_help_rate` | IR : emploi à domicile, taux du crédit (%) |
| `ir_domicile_plafond` | `home_help_cap` | IR : emploi à domicile, plafond de dépenses (€/an) |
| `ir_domicile_majoration` | `home_help_increase_per_person` | IR : emploi à domicile, majoration par personne (€/an) |
| `ir_domicile_plafond_max` | `home_help_cap_max` | IR : emploi à domicile, plafond majoré maximal (€/an) |
| `ir_domicile_plafond_an1` | `home_help_cap_first_year` | IR : emploi à domicile, plafond la 1re année d'emploi direct (€) |
| `ir_domicile_plafond_max_an1` | `home_help_cap_max_first_year` | IR : emploi à domicile, plafond majoré maximal la 1re année (€) |
| `ir_garde_taux` | `childcare_rate` | IR : garde d'enfant hors domicile, taux du crédit (%) |
| `ir_garde_plafond` | `childcare_cap` | IR : garde d'enfant hors domicile, plafond par enfant (€/an) |
| `ir_dons_taux` | `donations_rate` | IR : dons d'intérêt général, taux de la réduction (%) |
| `ir_dons_limite_revenu` | `donations_income_limit` | IR : dons, limite (% du revenu imposable) |
| `ir_dons_aide_taux` | `aid_donations_rate` | IR : dons aux personnes en difficulté, taux de la réduction (%) |
| `ir_dons_aide_plafond` | `aid_donations_cap` | IR : dons aux personnes en difficulté, plafond (€/an) |
| `ir_syndicat_taux` | `union_dues_rate` | IR : cotisation syndicale, taux du crédit (%) |
| `ir_syndicat_limite` | `union_dues_salary_limit` | IR : cotisation syndicale, limite (% du salaire imposable) |
| `ir_niches_plafond` | `tax_breaks_overall_cap` | IR : plafond global des niches fiscales (€/an) |
| `ir_pfu_taux` | `flat_tax_rate` | IR : prélèvement forfaitaire sur revenus du capital (%) |
| `ir_dividendes_abattement` | `dividend_allowance` | IR : dividendes au barème, abattement (%) |
| `ir_csg_deductible_capital` | `capital_deductible_csg` | IR : placements au barème, CSG déductible (% du montant brut) |
| `credit_effort_max` | `loan_debt_ratio_max` | Crédit immobilier : repère de taux d'effort, assurance comprise (%) |
| `credit_immo_duree_max` | `mortgage_duration_max` | Crédit immobilier : repère de durée (mois) |
| `credit_ira_immo_mois` | `mortgage_early_fee_months` | Remboursement anticipé immobilier : mois d'intérêts sur le capital remboursé |
| `credit_ira_immo_taux` | `mortgage_early_fee_rate` | Remboursement anticipé immobilier : plafond (% du capital restant dû) |
| `credit_ira_conso_seuil` | `consumer_early_fee_threshold` | Remboursement anticipé hors immobilier : sans indemnité jusqu'à (€ sur 12 mois) |
| `credit_ira_conso_taux` | `consumer_early_fee_rate` | Remboursement anticipé hors immobilier : plafond s'il reste plus d'un an (%) |
| `credit_ira_conso_taux_court` | `consumer_early_fee_rate_short` | Remboursement anticipé hors immobilier : plafond s'il reste un an ou moins (%) |

